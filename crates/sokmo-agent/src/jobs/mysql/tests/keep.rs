//! Restores that leave their copy beside the live database.

use super::super::keep::hex;
use super::*;

const KEPT: &str = "shop_restored_20270103_040506";
const PLAN: &str = "sokmo-plan:owner-1:shop_restored_20270103_040506";
const RESTORING: &str = "sokmo-restore:owner-1:shop_restored_20270103_040506";
const COMPLETE: &str = "sokmo:owner-1:shop_restored_20270103_040506";

fn keep(server: &Server, text: &str, mysql: &str) -> (Option<JobProblem>, JobStatus, String) {
    let (object, key) = seal(&packed(text));
    read_as(server, object, &key, mysql, Some(KEPT))
}

fn dump(server: &Server) -> String {
    match server.kind() {
        DatabaseKind::Mariadb => mariadb_dump(),
        _ => DUMP.into(),
    }
}

/// What root of the database was asked, one statement each.
fn statements(server: &Server) -> Vec<String> {
    let all = all(server, "root");
    all.split(";\n").map(|sql| format!("{sql};")).collect()
}

#[test]
fn a_restore_keeps_a_closed_copy_and_the_list_of_its_events() {
    for server in [server(), mariadb()] {
        let (problem, status, read) = keep(&server, &dump(&server), READ);
        assert_eq!(problem, None);
        assert_eq!(status.restored.unwrap().tables, 1);
        assert!(read.contains(
            "EVENT `tick` ON SCHEDULE EVERY 1 SECOND STARTS '2026-12-24 05:00:00' ON COMPLETION NOT PRESERVE DISABLE DO"
        ));
        assert!(!read.contains("ENABLE DO") && !read.contains("DEFINER=`shop`@`127.0.0.1`"));

        let asked = statements(&server);
        let at = |text: &str| {
            let found: Vec<_> = (0..asked.len()).filter(|at| asked[*at].contains(text)).collect();
            assert_eq!(found.len(), 1, "{text} in {asked:#?}");
            found[0]
        };
        let order = [
            at("CREATE USER"),
            at("GRANT SELECT"),
            at(&format!(
                "CREATE DATABASE `{KEPT}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"
            )),
            at(RESTORING),
            at(&format!("ALTER USER IF EXISTS '{ACCOUNT}'@'localhost' ACCOUNT LOCK")),
            at("processlist"),
            at("FROM information_schema.events"),
            at("REPLACE INTO `sokmo-copies`.events_on"),
            at(COMPLETE),
        ];
        assert!(order.is_sorted(), "{order:?}");
        assert!(asked[order[8]].contains("ACCOUNT LOCK"));
        // ["tick"] and []
        let row = format!("('{ACCOUNT}', CONVERT(X'5B227469636B225D' USING utf8mb4), CONVERT(X'5B5D' USING utf8mb4))");
        assert!(asked[order[7]].contains(&row));
        let grant = &asked[order[1]];
        assert!(grant.contains(", EVENT\n") && !grant.contains("*.*") && !grant.contains("ALL"));
        assert!(grant.contains(&format!(r"ON `{}`.* TO", KEPT.replace('_', "\\_"))));

        // Root never reads what came with the backup, and nothing touches the site's database.
        let root = asked.concat();
        assert!(!root.contains("DROP DATABASE") && !root.contains("`shop`") && !root.contains("FROM `"));
        assert!(!all(&server, ACCOUNT).contains("`shop`"));
    }
}

/// The state that each statement leaves, and what a clean-up removes then. Every statement counts by itself.
#[test]
fn a_cut_after_any_statement_leaves_nothing_that_a_cleanup_takes_for_another() {
    for make in [server, mariadb] {
        let server = make();
        assert_eq!(keep(&server, &dump(&server), READ).0, None);
        let (mut mark, mut copy, mut seen) = (None, false, Vec::new());
        for sql in statements(&server) {
            copy |= sql.contains(&format!("CREATE DATABASE `{KEPT}`"));
            mark = [PLAN, RESTORING, COMPLETE]
                .into_iter()
                .find(|mark| sql.contains(mark))
                .or(mark);
            if seen.last() != Some(&(mark, copy)) {
                seen.push((mark, copy));
            }
        }
        assert_eq!(
            seen,
            [
                (None, false),
                (Some(PLAN), false),
                (Some(PLAN), true),
                (Some(RESTORING), true),
                (Some(COMPLETE), true),
            ]
        );

        for (mark, copy) in seen {
            for failed in [false, true] {
                let server = make();
                let there = if copy {
                    format!("there\t{KEPT}\n")
                } else {
                    String::new()
                };
                let account = mark
                    .map(|mark| format!("restore\t{ACCOUNT}\t{mark}\n"))
                    .unwrap_or_default();
                server.left.replace(there + &account);
                if failed {
                    clean_failed(&server, server.kind(), Cleanup::Unit, ID).unwrap();
                } else {
                    clean(&server, server.kind()).unwrap();
                }
                let root = all(&server, "root");
                let proven = mark == Some(RESTORING) || (failed && mark == Some(COMPLETE));
                assert_eq!(root.contains(&format!("DROP DATABASE IF EXISTS `{KEPT}`")), proven);
                // An account stays beside a database that it cannot prove, so that somebody hears of it.
                let gone = proven || (mark == Some(PLAN) && !copy);
                assert_eq!(root.contains(&format!("DROP USER IF EXISTS '{ACCOUNT}'")), gone);
                assert_eq!(root.contains("ACCOUNT LOCK"), gone || mark == Some(PLAN));
                // Only its own job may ask for the copy that is complete.
                let own = format!("(user = '{}' AND ", if failed { ACCOUNT } else { "" });
                assert!(root.contains(&own));
                assert!(root.contains("LIKE 'sokmo-restore:%'") && root.contains("LIKE 'sokmo-plan:%'"));
            }
        }
    }
}

/// Parameters of routines and new tables take these from the database.
#[test]
fn a_copy_has_the_character_set_and_the_collation_of_the_live_database() {
    for make in [server, mariadb] {
        for (said, expected) in [
            (
                "utf8mb4\tutf8mb4_unicode_ci\n",
                "CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;",
            ),
            (
                "latin1\tlatin1_swedish_ci\n",
                "CHARACTER SET latin1 COLLATE latin1_swedish_ci;",
            ),
        ] {
            let server = Server {
                defaults: said,
                ..make()
            };
            server.job(&server.site()).make_kept(KEPT).unwrap();
            let root = all(&server, "root");
            assert!(root.contains("FROM information_schema.schemata\n    WHERE schema_name = 'shop'"));
            assert!(root.contains(&format!("CREATE DATABASE `{KEPT}` {expected}")), "{root}");
        }
        // The database can be gone, and only a word becomes a part of a statement.
        for (said, problem) in [
            ("", JobProblem::DatabaseMissing),
            ("utf8mb4\n", JobProblem::DatabaseMissing),
            ("utf8mb4\t\n", JobProblem::DatabaseMissing),
            ("utf8mb4\tx; DROP DATABASE shop\n", JobProblem::DatabaseMissing),
            ("utf8`\tutf8mb4_bin\n", JobProblem::DatabaseMissing),
        ] {
            let server = Server {
                defaults: said,
                ..make()
            };
            let error = server.job(&server.site()).make_kept(KEPT).unwrap_err();
            assert_eq!(error.downcast_ref(), Some(&problem), "{said}");
            assert!(!all(&server, "root").contains("CREATE"));
        }
        // A test makes its copy as before.
        let server = make();
        server.job(&server.site()).make_copy().unwrap();
        assert!(all(&server, "root").contains(&format!("CREATE DATABASE `{COPY}` CHARACTER SET utf8mb4;")));
    }
}

/// `café` can come back with other letters, and an event for a moment that passed not at all.
#[test]
fn events_that_the_copy_does_not_have_stand_apart() {
    for make in [server, mariadb] {
        let server = Server {
            events_on: "off\t7469636B\noff\t636166C383C2A9\n",
            ..make()
        };
        let on = ["café", "tick", "once"].map(String::from);
        server.job(&server.site()).keep(KEPT, &on).unwrap().unwrap();
        let list = |names: &str| format!("CONVERT(X'{}' USING utf8mb4)", hex(names.as_bytes()));
        let row = format!("('{ACCOUNT}', {}, {})", list(r#"["tick"]"#), list(r#"["café","once"]"#));
        assert!(all(&server, "root").contains(&row), "{row}");
    }
}

#[test]
fn a_complete_copy_goes_only_with_its_own_job() {
    let other = ACCOUNT.replace("ab", "ac");
    for server in [server(), mariadb()] {
        server.left.replace(format!("restore\t{other}\t{COMPLETE}\n"));
        clean_failed(&server, server.kind(), Cleanup::Unit, ID).unwrap();
        clean(&server, server.kind()).unwrap();
        assert!(!all(&server, "root").contains("DROP"));
    }
}

#[test]
fn only_a_mark_of_a_restored_copy_proves_one() {
    assert_eq!(Mark::read(PLAN), Some(Mark::Planned(KEPT)));
    assert_eq!(Mark::read(RESTORING), Some(Mark::Unfinished(KEPT)));
    assert_eq!(Mark::read(COMPLETE), Some(Mark::Finished(KEPT)));
    for mark in [
        "sokmo:job",
        "sokmo:owner-1",
        "sokmo-restore:owner-1:shop",
        "sokmo-restore:owner-1:mysql",
        "sokmo-restore:owner-1:shop_before_20270103_040506",
        "sokmo-restore:owner-1:shop_restored_1",
        "sokmo-restore:owner-1:shop`_restored_20270103_040506",
        "sokmo-restore:own'er:shop_restored_20270103_040506",
        "sokmo-restore::shop_restored_20270103_040506",
        "shop_restored_20270103_040506",
    ] {
        assert_eq!(Mark::read(mark), None, "{mark}");
    }
}

#[test]
fn nothing_is_made_beside_another_copy_or_for_a_backup_that_does_not_fit() {
    let other = "shop_restored_20261231_235959";
    for make in [server, mariadb] {
        for (copies, problem) in [
            (format!("copy\t{KEPT}\n"), Some(JobProblem::CopyExists)),
            (
                format!("copy\t{other}\nmark\tsokmo:owner-1:{other}\n"),
                Some(JobProblem::CopyExists),
            ),
            // Somebody else made this one.
            (format!("copy\t{other}\n"), None),
            // And somebody removed this one by hand.
            (format!("mark\tsokmo:owner-1:{other}\n"), None),
        ] {
            let server = Server {
                copies: copies.clone(),
                ..make()
            };
            assert_eq!(keep(&server, &dump(&server), READ).0, problem, "{copies}");
            let root = all(&server, "root");
            assert!(root.contains("LIKE 'sokmo:owner-1:%'"));
            assert_eq!(root.contains("CREATE"), problem.is_none(), "{copies}");
        }

        let full = make();
        full.free.set(1 << 30);
        assert_eq!(keep(&full, &dump(&full), READ).0, Some(JobProblem::DiskSpace));
        assert!(!all(&full, "root").contains("CREATE"));
    }
    let old = Server {
        version: "8.4.13",
        ..server()
    };
    assert_eq!(keep(&old, DUMP, READ).0, Some(JobProblem::OlderPostgres));
    assert!(!all(&old, "root").contains("CREATE"));
}

#[test]
fn a_restore_says_what_did_not_load_and_a_test_does_not() {
    let fails = |error: &str| format!("cat >/dev/null; echo \"{error}\" >&2; exit 1");
    let denied = fails("ERROR 1142 (42000) at line 9: SELECT command denied for table 'kept'");
    let sequence = mariadb_dump().replace(
        "  `id` bigint NOT NULL AUTO_INCREMENT,\n",
        "  `id` bigint NOT NULL DEFAULT nextval(`shop`.`numbers`),\n",
    );
    // The name of a sequence in a row is only text.
    let row = mariadb_dump().replace("(1,'", "(1,'  `a` int DEFAULT nextval(");
    for (text, problem) in [
        (&mariadb_dump(), JobProblem::UsesOtherDatabase),
        (&sequence, JobProblem::UsesSequence),
        (&row, JobProblem::UsesOtherDatabase),
    ] {
        assert_eq!(keep(&mariadb(), text, &denied).0, Some(problem));
        assert_eq!(try_text(&mariadb(), text, &denied).0, Some(JobProblem::RestoreFailed));
    }
    // A view that calls a function there.
    let routine = fails("ERROR 1370 (42000) at line 9: execute command denied for routine 'other.f'");
    assert_eq!(keep(&server(), DUMP, &routine).0, Some(JobProblem::UsesOtherDatabase));
    assert_eq!(try_text(&server(), DUMP, &routine).0, Some(JobProblem::RestoreFailed));

    let large = DUMP.replace("(1,'", &format!("(1,'{}", "x".repeat(3 << 20)));
    for number in [1153, 2006, 2013] {
        let said = fails(&format!("ERROR {number} (HY000) at line 9: it ended"));
        assert_eq!(keep(&server(), &large, &said).0, Some(JobProblem::RowTooLarge));
        // No row is that large, so the server stopped for another reason.
        assert_eq!(keep(&server(), DUMP, &said).0, Some(JobProblem::DatabaseUnavailable));
        assert_eq!(try_text(&server(), &large, &said).0, Some(JobProblem::RestoreFailed));
    }
    // The client can also end before it has read the large row to its end.
    let early = "head -c 2500000 >/dev/null; echo 'ERROR 2013 (HY000) at line 9: gone' >&2; exit 1";
    assert_eq!(keep(&server(), &large, early).0, Some(JobProblem::RowTooLarge));

    let other = fails("ERROR 1064 (42000) at line 9: near 'ERROR 1142 (42000)'");
    assert_eq!(keep(&server(), DUMP, &other).0, Some(JobProblem::RestoreFailed));
}

#[test]
fn a_copy_with_an_event_that_is_on_is_never_complete() {
    for make in [server, mariadb] {
        let on = Server {
            events_on: "off\t61\non\t7469636B\n",
            ..make()
        };
        assert_eq!(keep(&on, &dump(&on), READ).0, Some(JobProblem::EventsOn));
        let root = all(&on, "root");
        assert!(!root.contains(COMPLETE) && !root.contains("sokmo-copies"));

        // A form that nobody knows.
        let server = make();
        let odd = dump(&server).replace(" ON COMPLETION NOT PRESERVE ENABLE DO", " ENABLE DO");
        assert_eq!(keep(&server, &odd, READ).0, Some(JobProblem::EventsOn));
        assert!(!all(&server, "root").contains(COMPLETE));
    }
}

#[test]
fn a_restore_that_is_cut_at_its_end_is_not_complete() {
    for make in [server, mariadb] {
        for query in ["processlist", "information_schema.events", "sokmo-copies"] {
            let server = Server {
                refuse_query: Some(query),
                ..make()
            };
            let error = server.job(&server.site()).keep(KEPT, &[]).unwrap_err();
            assert_eq!(error.downcast_ref(), Some(&JobProblem::DatabaseUnavailable), "{query}");
        }
        // A table that did not come back.
        let less = Server { counts: "", ..make() };
        assert_eq!(keep(&less, &dump(&less), READ).0, Some(JobProblem::RestoreIncomplete));
        assert!(!all(&less, "root").contains(COMPLETE));
    }
}
