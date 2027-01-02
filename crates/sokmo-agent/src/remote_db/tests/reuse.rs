use super::*;
use crate::registry::Record;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};

use DatabaseKind::{Mariadb, Mysql, Postgresql};

const REFUSAL: &str = "Revoke the previous database grant first";
const FREE: &str = "free\n";

fn entry(kind: DatabaseKind, owner: &str, name: &str, access: &str) -> Value {
    json!({"site":{"name":name, "owner":owner, "kind":kind}, "access":access,
        "source":"10.8.1.4", "address":"10.8.2.8", "public":false})
}

fn closed(kind: DatabaseKind) -> Value {
    entry(kind, "old", "shop_report", "Revoked")
}

type Catalogue<'a> = &'a dyn Fn(&str) -> Result<String>;

struct Server<'a> {
    kind: DatabaseKind,
    state: RefCell<String>,
    answer: Option<&'a str>,
    questions: Cell<usize>,
    writes: Cell<usize>,
    cut: usize,
    local: Option<&'a str>,
    catalogue: Option<Catalogue<'a>>,
}

impl Server<'_> {
    fn new(kind: DatabaseKind) -> Self {
        Self {
            kind,
            state: serde_json::to_string_pretty(&[closed(kind)]).unwrap().into(),
            answer: Some(FREE),
            questions: Cell::new(0),
            writes: Cell::new(0),
            cut: usize::MAX,
            local: None,
            catalogue: None,
        }
    }

    fn request(&self) -> Result<()> {
        self.request_for("new", "a")
    }

    fn request_for(&self, owner: &str, letter: &str) -> Result<()> {
        let mut request = entry(self.kind, owner, "shop_report", "Pending");
        request.as_object_mut().unwrap().remove("access");
        request["operation"] = json!("grant");
        request["password"] = json!(letter.repeat(32));
        execute(self, &serde_json::to_vec(&request)?)
    }

    fn refused(&self) {
        let before = self.state.borrow().clone();
        assert_eq!(self.request().unwrap_err().to_string(), REFUSAL);
        assert_eq!(self.state.borrow().as_bytes(), before.as_bytes());
        assert_eq!(self.writes.get(), 0);
    }

    fn write(&self) -> Result<()> {
        ensure!(self.writes.get() < self.cut, "power cut");
        self.writes.set(self.writes.get() + 1);
        Ok(())
    }

    fn check(&self, args: &[&str], sql: &str) -> Result<String> {
        self.questions.set(self.questions.get() + 1);
        assert!(args.contains(&"--kill-after=2"));
        let kind = if args.contains(&"/usr/bin/psql") {
            Postgresql
        } else {
            self.kind
        };
        let (client, databases, logins) = match kind {
            Postgresql => ("/usr/bin/psql", "pg_database", "pg_roles"),
            Mysql => ("/usr/bin/mysql", "information_schema.schemata", "mysql.user"),
            Mariadb => ("/usr/bin/mariadb", "information_schema.schemata", "mysql.global_priv"),
        };
        assert!(args.contains(&client));
        assert!(sql.contains(databases) && sql.contains(logins));
        assert!(sql.matches("'shop_report'").count() >= 2);
        if kind != Postgresql {
            assert!(!sql.to_lowercase().contains("host"));
        }
        if let Some(ask) = self.catalogue {
            return ask(sql);
        }
        Ok(self.answer.context("no answer")?.into())
    }
}

impl Host for Server<'_> {
    fn config(&self, path: &str) -> Result<Option<String>> {
        Ok(match path {
            STATE => Some(self.state.borrow().clone()),
            "/var/lib/sokmo/database.json" => Some(json!({"kind": self.kind, "version":"1"}).to_string()),
            _ => None,
        })
    }

    fn records(&self) -> Result<Vec<Record>> {
        let Some(name) = self.local else { return Ok(vec![]) };
        ensure!(!name.is_empty(), "unreadable site");
        let mut site = crate::tests::spec(1);
        site.database = Some(name.into());
        Ok(vec![Record::decode(
            &json!({"site":site,"uid":1001}).to_string(),
            None,
        )?])
    }

    fn exists(&self, path: &str) -> Result<bool> {
        Ok(self.config(path)?.is_some())
    }

    fn save(&self, path: &str, data: &[u8]) -> Result<()> {
        self.write()?;
        if path == STATE {
            self.state.replace(std::str::from_utf8(data)?.into());
        }
        Ok(())
    }

    fn install(&self, _: &str, _: Option<&str>) -> Result<()> {
        self.write()
    }

    fn run(&self, program: &str, args: &[&str], input: &[u8], _: &[i32]) -> Result<String> {
        let sql = std::str::from_utf8(input)?;
        let answer = match program {
            UFW if args == ["status"] => "Status: active",
            "/usr/bin/timeout" if sql.contains("'free'") => return self.check(args, sql),
            "/usr/bin/pg_lsclusters" => "18 main 5432 online postgres",
            "/usr/sbin/runuser" if args.contains(&"read") => "+local all all peer\n",
            "/usr/bin/timeout" if sql.contains("pg_hba_file_rules") => "t",
            "/usr/sbin/runuser" if sql.starts_with("DO ") => "",
            "/usr/sbin/ip" => r#"[{"addr_info":[{"local":"10.8.2.8"}]}]"#,
            "/usr/bin/cat" => "MemTotal: 4194304 kB",
            "/usr/bin/timeout" if sql.contains("@@bind_address") => "10.8.2.8",
            "/usr/bin/timeout" if sql.starts_with("SELECT 'database'") => "",
            _ if sql.contains("CREATE DATABASE") => {
                let grants = registry(self)?;
                assert!(grants.iter().any(|g| g.site.owner == "new"));
                assert!(!grants.iter().any(|g| g.site.owner == "old"));
                self.write()?;
                ""
            }
            UFW | "/usr/bin/pg_ctlcluster" | "/usr/bin/systemctl" | "/usr/sbin/runuser" => {
                self.write()?;
                ""
            }
            _ => bail!("unexpected program {program}"),
        };
        Ok(answer.into())
    }
}

fn reuse(kind: DatabaseKind) -> Result<()> {
    let server = Server::new(kind);
    let other = entry(kind, "other", "blog", "Active");
    let mut second = closed(kind);
    second["site"]["owner"] = json!("second");
    server.state.replace(json!([closed(kind), other, second]).to_string());
    server.request()?;
    assert!(server.questions.get() > 0);
    let grants = registry(&server)?;
    assert_eq!(grants.len(), 2);
    assert_eq!(grants[0].site.owner, "other");
    assert_eq!(grants[1].site.owner, "new");
    assert!(grants[1].access == Access::Active && grants[1].logins.is_empty());
    // A late request of the old site reaches neither the new grant nor its database.
    let (before, writes) = (server.state.borrow().clone(), server.writes.get());
    for copies in [
        json!({"drop_database": false}),
        json!({"drop_database": true, "copies": []}),
    ] {
        let mut late = json!({"operation":"revoke", "site":closed(kind)["site"]});
        late.as_object_mut()
            .unwrap()
            .extend(copies.as_object().unwrap().clone());
        execute(&server, &serde_json::to_vec(&late)?)?;
        assert_eq!(*server.state.borrow(), before);
        assert_eq!(server.writes.get(), writes);
    }
    // A late retry with the old site's password cannot change the new login.
    let before = server.state.borrow().clone();
    let writes = server.writes.get();
    assert_eq!(server.request_for("old", "b").unwrap_err().to_string(), REFUSAL);
    assert_eq!(server.state.borrow().as_bytes(), before.as_bytes());
    assert_eq!(server.writes.get(), writes);
    Ok(())
}

#[test]
fn postgresql_reuses_a_closed_grant() -> Result<()> {
    reuse(Postgresql)
}

#[test]
fn mysql_reuses_a_closed_grant() -> Result<()> {
    reuse(Mysql)
}

#[test]
fn mariadb_reuses_a_closed_grant() -> Result<()> {
    reuse(Mariadb)
}

#[test]
fn only_a_complete_answer_frees_a_name() -> Result<()> {
    for kind in DatabaseKind::ALL {
        for answer in [
            None,
            Some(""),
            Some("fre"),
            Some("free"),
            Some("free\ntaken\n"),
            Some("taken\n"),
            Some("database\n"),
            Some("login\n"),
        ] {
            let mut server = Server::new(kind);
            server.answer = answer;
            server.refused();
            assert_eq!(server.questions.get(), 1);
            server.answer = Some(FREE);
            server.request()?;
        }
    }
    Ok(())
}

#[test]
fn another_use_of_the_name_or_owner_stops_reuse() -> Result<()> {
    let mut personal = entry(Postgresql, "other", "shop", "Active");
    personal["logins"] = json!(["shop_report"]);
    let mut old = closed(Postgresql);
    old["logins"] = json!(["shop_report_ann"]);
    for conflict in [
        personal,
        old,
        entry(Postgresql, "second", "shop_report", "Active"),
        entry(Postgresql, "second", "shop_report", "Pending"),
        entry(Postgresql, "second", "shop_report", "Revoking"),
        entry(Postgresql, "new", "blog", "Active"),
        entry(Postgresql, "new", "shop_report", "Pending"),
        entry(Mysql, "new", "shop_report", "Revoked"),
    ] {
        let server = Server::new(Postgresql);
        let before = server.state.replace(json!([closed(Postgresql), conflict]).to_string());
        server.refused();
        assert_eq!(server.questions.get(), 0);
        server.state.replace(before);
        server.request()?;
    }
    Ok(())
}

#[test]
fn an_unreadable_or_conflicting_record_keeps_the_grant() -> Result<()> {
    let mut server = Server::new(Postgresql);
    let before = server.state.replace("[{".into());
    assert!(server.request().is_err());
    assert_eq!(*server.state.borrow(), "[{");
    server.state.replace(before);
    for name in ["", "shop_report"] {
        server.local = Some(name);
        server.refused();
    }
    server.local = Some("blog");
    server.request()
}

#[test]
fn a_power_cut_never_leaves_a_gap_between_grants() -> Result<()> {
    for kind in DatabaseKind::ALL {
        let complete = Server::new(kind);
        complete.request()?;
        let after = complete.state.borrow();
        for cut in 0..=complete.writes.get() {
            let mut server = Server::new(kind);
            server.cut = cut;
            let before = server.state.borrow().clone();
            let result = server.request();
            assert_eq!(result.is_ok(), cut == complete.writes.get());
            if cut == 0 {
                assert_eq!(*server.state.borrow(), before);
            } else {
                let grants = registry(&server)?;
                assert_eq!(grants.len(), 1);
                assert_eq!(grants[0].site.owner, "new");
                assert!(matches!(grants[0].access, Access::Pending | Access::Active));
            }
            server.cut = usize::MAX;
            server.request()?;
            assert_eq!(*server.state.borrow(), *after);
        }
    }
    Ok(())
}

#[test]
fn a_copy_or_a_personal_login_left_in_postgresql_keeps_the_name() -> Result<()> {
    for mark in [
        "sokmo:old:",
        "sokmo-restore:old:",
        "sokmo:old:login:",
        "_before_",
        "_restored_",
    ] {
        let server = Server::new(Postgresql);
        let answer = |sql: &str| Ok(if sql.contains(mark) { "taken\n" } else { FREE }.into());
        let server = Server {
            catalogue: Some(&answer),
            ..server
        };
        server.refused();
        assert_eq!(server.questions.get(), 1);
    }
    Ok(())
}

#[test]
fn a_copy_left_in_mysql_or_mariadb_keeps_the_name() -> Result<()> {
    for kind in [Mysql, Mariadb] {
        for mark in ["sokmo:old:%", "sokmo-restore:old:%", "sokmo-plan:old:%"] {
            let answer = |sql: &str| {
                let looks = sql.contains(&format!("LIKE '{mark}'"));
                Ok(if looks { "copy\n" } else { FREE }.into())
            };
            let server = Server {
                catalogue: Some(&answer),
                ..Server::new(kind)
            };
            server.refused();
            assert_eq!(server.questions.get(), 1);
        }
    }
    Ok(())
}

#[test]
fn even_a_locked_account_on_another_host_keeps_the_name() -> Result<()> {
    for kind in [Mysql, Mariadb] {
        let account = |sql: &str| {
            assert!(sql.contains("user = 'shop_report'"));
            assert!(!sql.to_lowercase().contains("locked"));
            Ok("login\n".into())
        };
        let server = Server {
            catalogue: Some(&account),
            ..Server::new(kind)
        };
        server.refused();
        assert_eq!(server.questions.get(), 1);
    }
    Ok(())
}

#[test]
#[ignore = "needs the programs of a PostgreSQL"]
fn postgresql_keeps_the_name_until_the_last_copy_and_login_are_gone() -> Result<()> {
    let cluster = Cluster::new()?;
    ensure!(cluster.restart()?);
    let ask = |sql: &str| cluster.sql(sql);
    let server = Server {
        catalogue: Some(&ask),
        ..Server::new(Postgresql)
    };
    ask("CREATE DATABASE shop_report")?;
    server.refused();
    ask("ALTER DATABASE shop_report RENAME TO shop_report_before_20261223_040506")?;
    server.refused();
    ask("ALTER DATABASE shop_report_before_20261223_040506 RENAME TO saved")?;
    ask("COMMENT ON DATABASE saved IS 'sokmo:old:019b4d3c-7a00-7c3e-9b1a-0123456789ab'")?;
    server.refused();
    ask("DROP DATABASE saved")?;
    ask("CREATE ROLE shop_report NOLOGIN")?;
    server.refused();
    ask("DROP ROLE shop_report; CREATE ROLE shop_report_ann LOGIN;
         COMMENT ON ROLE shop_report_ann IS 'sokmo:old:login:read'")?;
    server.refused();
    ask("DROP ROLE shop_report_ann")?;
    server.request()
}

#[test]
#[ignore = "needs a real MySQL or MariaDB"]
fn every_mysql_or_mariadb_host_counts_even_after_the_database_goes() -> Result<()> {
    let bin = std::path::PathBuf::from(std::env::var("SOKMO_TEST_MYSQL_BIN")?);
    let kind = if bin.join("mariadb").exists() { Mariadb } else { Mysql };
    let ask = |sql: &str| {
        let out = Command::new(bin.join(kind.key()))
            .args([
                "--no-defaults",
                "--protocol=socket",
                "--user=root",
                "--batch",
                "--skip-column-names",
                "-e",
                sql,
            ])
            .output()?;
        ensure!(out.status.success(), "client failed");
        Ok(String::from_utf8(out.stdout)?)
    };
    let server = Server {
        catalogue: Some(&ask),
        ..Server::new(kind)
    };
    ask("CREATE DATABASE shop_report")?;
    server.refused();
    ask("DROP DATABASE shop_report")?;
    for host in ["localhost", "192.0.2.5", "%"] {
        ask(&format!("CREATE USER 'shop_report'@'{host}' ACCOUNT LOCK"))?;
        server.refused();
        ask(&format!("DROP USER 'shop_report'@'{host}'"))?;
    }
    for mark in ["sokmo", "sokmo-restore", "sokmo-plan"] {
        let mark = format!("{mark}:old:shop_report_restored_20270103_040506");
        let identity = match kind {
            Mariadb => format!("IDENTIFIED VIA unix_socket AS 'root' OR unix_socket AS '{mark}'"),
            _ => format!("COMMENT '{mark}'"),
        };
        ask(&format!(
            "CREATE USER '019b4d3c7a007c3e9b1a0123456789ab'@'localhost' {identity}"
        ))?;
        server.refused();
        ask("DROP USER '019b4d3c7a007c3e9b1a0123456789ab'@'localhost'")?;
    }
    server.request()
}

#[test]
fn changing_programs_needs_a_clear_answer_from_both() -> Result<()> {
    for kind in [Mysql, Mariadb] {
        let server = Server::new(kind);
        server.state.replace(json!([closed(Postgresql)]).to_string());
        for unavailable in ["pg_roles", "information_schema.schemata"] {
            let ask = |sql: &str| Ok(if sql.contains(unavailable) { "" } else { FREE }.into());
            let doubtful = Server {
                catalogue: Some(&ask),
                ..Server::new(kind)
            };
            doubtful.state.replace(server.state.borrow().clone());
            doubtful.refused();
        }
        server.request()?;
    }
    Ok(())
}
