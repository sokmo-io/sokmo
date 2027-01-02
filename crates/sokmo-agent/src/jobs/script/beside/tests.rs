use std::io::Write;

use super::super::{DUMP, Script};
use super::*;

/// In pieces of every kind of size, because a line can be cut anywhere.
fn through(text: &str) -> (String, usize, Found) {
    let mut results = [1, 7, 100, text.len()].map(|size| {
        let mut out = Vec::new();
        let mut script = Script::beside(&mut out);
        for piece in text.as_bytes().chunks(size) {
            script.write_all(piece).unwrap();
        }
        script.finish().unwrap();
        let (tables, found) = (script.tables(), script.found());
        (String::from_utf8(out).unwrap(), tables, found)
    });
    assert!(results.windows(2).all(|two| two[0] == two[1]));
    std::mem::take(&mut results[0])
}

/// As `mysqldump` writes one. `rest` is what follows the name.
fn event(name: &str, rest: &str) -> String {
    format!(
        "/*!50106 DROP EVENT IF EXISTS `{name}` */;\nDELIMITER ;;\n\
         /*!50106 CREATE*/ /*!50117 DEFINER=`shop`@`%`*/ /*!50106 EVENT `{name}` {rest} */ ;;\nDELIMITER ;\n"
    )
}

#[test]
fn a_kept_copy_gets_its_events_switched_off_and_nothing_else_changed() {
    let (kept, tables, found) = through(DUMP);
    let expected = DUMP
        .replace("DEFINER=`shop`@`127.0.0.1`", "")
        .replace("DEFINER=`sh``op`@`%`", "")
        .replace("ALTER DATABASE `shop` ", "ALTER DATABASE  ")
        .replace("NOT PRESERVE ENABLE DO", "NOT PRESERVE DISABLE DO");
    assert_eq!(kept, expected);
    assert_eq!(tables, 1);
    assert_eq!(found.events_on, ["tick"]);
    assert!(!found.unread_event && !found.sequence);
    assert_eq!(found.longest, DUMP.lines().map(str::len).max().unwrap());
}

#[test]
fn only_events_that_were_on_are_in_the_list() {
    let every = "ON SCHEDULE EVERY 1 DAY STARTS '2026-01-01 00:00:00' ON COMPLETION";
    let longest = "`".repeat(64).replace('`', "``");
    let names = [
        "beat",
        "a `` ON COMPLETION PRESERVE ENABLE",
        "日本語の予定",
        longest.as_str(),
    ];
    for name in names {
        for (state, on) in [
            ("ENABLE", true),
            ("DISABLE", false),
            ("DISABLE ON SLAVE", false),
            ("DISABLE ON REPLICA", false),
        ] {
            for keeps in ["PRESERVE", "NOT PRESERVE"] {
                let rest = |state: &str| {
                    format!("{every} {keeps} {state} COMMENT 'ON COMPLETION PRESERVE ENABLE ' DO set @a = 'ENABLE'")
                };
                let (kept, _, found) = through(&event(name, &rest(state)));
                let expected = event(name, &rest("DISABLE")).replace("DEFINER=`shop`@`%`", "");
                assert_eq!(kept, expected);
                let listed: Vec<_> = on.then(|| name.replace("``", "`")).into_iter().collect();
                assert_eq!((found.events_on, found.unread_event), (listed, false), "{name} {state}");
            }
        }
    }
}

#[test]
fn an_event_that_nobody_can_read_is_told() {
    let known = event(
        "a",
        "ON SCHEDULE EVERY 1 DAY ON COMPLETION PRESERVE ENABLE DO set @a = 1",
    );
    assert!(!through(&known).2.unread_event);
    for (from, to) in [
        ("ON COMPLETION PRESERVE ", ""),
        ("PRESERVE ENABLE", "ENABLE"),
        ("ENABLE", "ENABLED"),
        ("ENABLE", "SLEEPS"),
        ("/*!50117 DEFINER=`shop`@`%`*/ ", ""),
        ("/*!50106 EVENT `a`", "/*!50106 EVENT a"),
        ("EVERY 1 DAY", &format!("EVERY {} DAY", "1".repeat(2000))),
    ] {
        let found = through(&known.replacen(from, to, 1)).2;
        assert!(found.unread_event && found.events_on.is_empty(), "{to}");
    }
}

#[test]
fn a_body_that_looks_like_an_event_stays() {
    let body = "/*!50106 CREATE*/ /*!50117 */ /*!50106 EVENT `b` ON COMPLETION PRESERVE ENABLE DO";
    let dump = format!("DELIMITER ;;\nCREATE PROCEDURE p() set @a = 'x;;\n{body}' ;;\nDELIMITER ;\n");
    let (kept, _, found) = through(&dump);
    assert_eq!(kept, dump);
    assert!(found.events_on.is_empty() && !found.unread_event);
}

#[test]
fn a_default_from_a_sequence_is_seen_only_in_a_column() {
    let column = "CREATE TABLE `t` (\n  `id` int(11) NOT NULL DEFAULT nextval(`shop`.`numbers`),\n);\n";
    assert!(through(column).2.sequence);
    for other in [
        "INSERT INTO `t` VALUES ('  `id` int DEFAULT nextval(');\n",
        "CREATE TABLE `t` (\n  `id` int(11) NOT NULL COMMENT 'nextval(',\n);\n",
    ] {
        assert!(!through(other).2.sequence, "{other}");
    }
}
