use super::listen_addresses::{NEXT_ADDRESSES, listeners};
use super::*;
use std::cell::{Cell, RefCell};
use std::{os::unix::fs::PermissionsExt, process::Command};

struct Rules {
    version: u16,
    file: RefCell<String>,
    loaded: RefCell<String>,
    reject_copies: bool,
    busy: Cell<bool>,
}

impl Rules {
    fn new(version: u16, file: &str) -> Self {
        Self {
            version,
            file: RefCell::new(file.into()),
            loaded: RefCell::default(),
            reject_copies: false,
            busy: Cell::new(false),
        }
    }
}

impl Host for Rules {
    fn config(&self, path: &str) -> Result<Option<String>> {
        ensure!(path == STATE, "unexpected file {path}");
        Ok(Some(serde_json::to_string(&[shop()?])?))
    }

    fn run(&self, program: &str, args: &[&str], input: &[u8], _: &[i32]) -> Result<String> {
        match program {
            "/usr/bin/pg_lsclusters" => Ok(format!("{} main 5432 online postgres", self.version)),
            "/usr/sbin/runuser" if args.contains(&"read") => Ok(format!("+{}", self.file.borrow())),
            "/usr/sbin/runuser" if args.contains(&"write") => {
                self.file.replace(std::str::from_utf8(input)?.into());
                Ok(String::new())
            }
            "/usr/bin/timeout" if std::str::from_utf8(input)?.contains("pg_hba_file_rules") => {
                ensure!(!self.busy.take(), "too many clients already");
                Ok(if self.reject_copies && self.file.borrow().contains("/^") {
                    "f"
                } else {
                    "t"
                }
                .into())
            }
            "/usr/bin/pg_ctlcluster" => {
                self.loaded.replace(self.file.borrow().clone());
                Ok(String::new())
            }
            _ => bail!("unexpected command {program}"),
        }
    }
}

fn shop() -> Result<Grant> {
    Ok(serde_json::from_str(
        r#"{"site":{"name":"shop","owner":"owner-shop"},"source":"10.8.1.4","address":"10.8.2.8",
            "public":false,"access":"Active","logins":["shop_report","shop_alex"]}"#,
    )?)
}

#[test]
fn remote_copies_follow_only_their_sites_personal_logins() -> Result<()> {
    let mut host = Rules::new(15, "local all all peer\n");
    let mut grants = [shop()?, shop()?];
    let other = &mut grants[1];
    other.site.name = "shop_2".into();
    other.site.owner = "owner-shop-2".into();
    other.public = true;
    other.source = "2001:db8::3".parse()?;
    other.address = "2001:db8::9".parse()?;
    other.logins = vec!["shop_2_alex".into()];
    let live = "host \"shop\" \"shop\",\"shop_report\",\"shop_alex\" 10.8.1.4/32 scram-sha-256\n";
    let second = "hostssl \"shop_2\" \"shop_2\",\"shop_2_alex\" 2001:db8::3/128 scram-sha-256\n";
    let block = |lines: &str| format!("local all all peer\n{BEGIN}\n{lines}{END}\n");
    hba(&host, &grants)?;
    assert_eq!(*host.file.borrow(), block(&format!("{live}{second}")));

    let copies =
        r#"host /^shop(_before_|_restored_)[0-9]{8}_[0-9]{6}$ "shop_report","shop_alex" 10.8.1.4/32 scram-sha-256"#;
    let others =
        r#"hostssl /^shop_2(_before_|_restored_)[0-9]{8}_[0-9]{6}$ "shop_2_alex" 2001:db8::3/128 scram-sha-256"#;
    for version in 16..=19 {
        host.version = version;
        hba(&host, &grants)?;
        assert_eq!(
            *host.file.borrow(),
            block(&format!("{live}{copies}\n{second}{others}\n"))
        );
    }
    grants[0].access = Access::Revoking;
    hba(&host, &grants)?;
    assert_eq!(*host.file.borrow(), block(&format!("{second}{others}\n")));
    grants[1].logins.clear();
    hba(&host, &grants)?;
    assert_eq!(
        *host.file.borrow(),
        block("hostssl \"shop_2\" \"shop_2\" 2001:db8::3/128 scram-sha-256\n")
    );
    Ok(())
}

#[test]
fn remote_copies_cannot_prevent_a_live_login_change() -> Result<()> {
    let mut host = Rules::new(16, "");
    let mut grants = [shop()?];
    hba(&host, &grants)?;
    assert!(host.file.borrow().contains("/^shop"));
    host.reject_copies = true;
    grants[0].logins.pop();
    hba(&host, &grants)?;
    let rules = host.loaded.borrow();
    assert!(rules.contains("host \"shop\" \"shop\",\"shop_report\" 10.8.1.4/32 scram-sha-256\n"));
    assert!(!rules.contains("shop_alex") && !rules.contains("/^shop"));
    Ok(())
}

#[test]
fn an_update_of_the_agent_opens_the_copies_of_connected_sites() -> Result<()> {
    let mut host = Rules::new(18, "");
    assert!(write_rules(&host, "18", &[shop()?], false)?);
    let before = host.file.borrow().clone();
    assert!(!before.contains("/^shop"));
    open_copies(&host)?;
    let after = host.file.borrow().clone();
    assert!(after.contains("/^shop") && *host.loaded.borrow() == after);
    open_copies(&host)?;
    assert_eq!(*host.file.borrow(), after);

    // Whoever closed the server behind these rules still finds them in front.
    let closed = |rules: &str| format!("local all all peer\n{rules}host all all 0.0.0.0/0 reject\n");
    host.file.replace(closed(&before));
    open_copies(&host)?;
    assert_eq!(*host.file.borrow(), closed(&after));

    // PostgreSQL 15 has no patterns, so nothing there changes.
    host.version = 15;
    host.file.replace(before.clone());
    open_copies(&host)?;
    assert_eq!(*host.file.borrow(), before);
    Ok(())
}

#[test]
fn a_busy_postgresql_does_not_close_the_copies() -> Result<()> {
    let host = Rules::new(18, "");
    let mut grants = [shop()?];
    hba(&host, &grants)?;
    let before = host.file.borrow().clone();
    assert!(before.contains("/^shop"));
    grants[0].logins.pop();
    host.busy.set(true);
    assert!(hba(&host, &grants).is_err());
    assert_eq!(*host.file.borrow(), before);
    assert_eq!(*host.loaded.borrow(), before);
    Ok(())
}

#[test]
fn only_a_question_about_one_database_waits_for_nobody() {
    let site = r#""site":{"name":"shop","owner":"owner-1"}"#;
    assert!(only_reads(
        format!(r#"{{"operation":"status",{site},"queue":true}}"#).as_bytes()
    ));
    for ask in [
        r#"{"together":{}}"#,
        r#"{"each":{"oldest":1,"newest":2}}"#,
        r#"{"error":{"id":1}}"#,
    ] {
        assert!(
            only_reads(format!(r#"{{"operation":"failures",{site},"ask":{ask}}}"#).as_bytes()),
            "{ask}"
        );
    }
    for other in [
        format!(r#"{{"operation":"revoke",{site},"drop_database":false}}"#),
        r#"{"operation":"status"}"#.into(),
        format!(r#"{{"operation":"failures",{site},"ask":{{"error":{{"id":"1; DROP TABLE jobs"}}}}}}"#),
        format!(r#"{{"operation":"failures",{site},"ask":{{"flush":{{}}}}}}"#),
        "{}".into(),
    ] {
        assert!(serde_json::from_str::<serde_json::Value>(&other).is_ok());
        assert!(!only_reads(other.as_bytes()), "{other}");
    }
}

/// The certificate script targets OpenSSL 3 on Ubuntu (servers and CI), and works with 4 too. Other
/// builds, such as LibreSSL on macOS, cannot run it, so these tests are skipped there with a note.
fn openssl_3() -> bool {
    let found = Command::new("openssl").arg("version").output().is_ok_and(|out| {
        ["OpenSSL 3", "OpenSSL 4"]
            .iter()
            .any(|v| out.stdout.starts_with(v.as_bytes()))
    });
    if !found {
        eprintln!("skipped: needs OpenSSL 3 on PATH, as on Ubuntu");
    }
    found
}

/// A PostgreSQL of its own, with its files where Ubuntu has them as far as the agent can tell. Of
/// what it saves, each statement and each file by itself, only the first ones happen.
struct Cluster {
    dir: tempfile::TempDir,
    bin: String,
    port: String,
    left: std::cell::Cell<usize>,
}

const CONFIG: &str = "/etc/postgresql/18/main";

/// Below the ports that Linux and macOS give to outgoing connections: one of those could take it
/// while PostgreSQL is stopped.
fn port_of_its_own() -> Option<u16> {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    (0..1000).find_map(|_| {
        let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let port = u16::try_from(20_000 + (std::process::id().wrapping_mul(16) + next) % 10_000).ok()?;
        std::net::TcpListener::bind(("127.0.0.1", port)).is_ok().then_some(port)
    })
}

impl Cluster {
    fn new() -> Result<Self> {
        let port = port_of_its_own().context("no free port")?;
        let cluster = Self {
            dir: tempfile::tempdir()?,
            bin: std::env::var("SOKMO_TEST_PG_BIN")?,
            port: port.to_string(),
            left: Default::default(),
        };
        let data = cluster.at("data");
        cluster.program("initdb", &["-A", "trust", "-U", "postgres", "-N", "-D", &data])?;
        for folder in ["etc/conf.d", "sokmo"] {
            fs::create_dir_all(cluster.at(folder))?;
        }
        // As on Ubuntu: a certificate of the server's own, and the folder after it.
        for name in ["own", "other"] {
            let status = Command::new("openssl")
                .args(["req", "-new", "-x509", "-nodes", "-days", "9", "-newkey", "rsa:2048"])
                .args(["-subj", "/CN=own.example.com", "-keyout"])
                .arg(cluster.at(&format!("etc/{name}.key")))
                .arg("-out")
                .arg(cluster.at(&format!("etc/{name}.pem")))
                .stderr(std::process::Stdio::null())
                .status()?;
            ensure!(status.success());
            fs::set_permissions(
                cluster.at(&format!("etc/{name}.key")),
                fs::Permissions::from_mode(0o600),
            )?;
        }
        let etc = cluster.at("etc");
        fs::write(
            cluster.at("etc/postgresql.conf"),
            format!(
                "data_directory = '{data}'\nhba_file = '{data}/pg_hba.conf'\nident_file = '{data}/pg_ident.conf'
port = {port}\nlisten_addresses = '127.0.0.1'\nunix_socket_directories = ''\nfsync = off
ssl = on\nssl_cert_file = '{etc}/own.pem'\nssl_key_file = '{etc}/own.key'\ninclude_dir = 'conf.d'\n"
            ),
        )?;
        Ok(cluster)
    }

    fn at(&self, name: &str) -> String {
        format!("{}/{name}", self.dir.path().display())
    }

    fn program(&self, name: &str, args: &[&str]) -> Result<bool> {
        let null = std::process::Stdio::null;
        let mut command = Command::new(format!("{}/{name}", self.bin));
        Ok(command.args(args).stdout(null()).stderr(null()).status()?.success())
    }

    fn restart(&self) -> Result<bool> {
        let etc = self.at("etc");
        self.program("pg_ctl", &["stop", "-w", "-m", "fast", "-D", &etc])?;
        self.program("pg_ctl", &["start", "-w", "-D", &etc])
    }

    fn sql(&self, sql: &str) -> Result<String> {
        let output = Command::new(format!("{}/psql", self.bin))
            .args([
                "-XAtq",
                "-U",
                "postgres",
                "-p",
                &self.port,
                "-d",
                "postgres",
                "-v",
                "ON_ERROR_STOP=1",
            ])
            .args(["-c", &sql.replace(CONFIG, &self.at("etc"))])
            .env("PGHOST", "127.0.0.1")
            .output()?;
        ensure!(
            output.status.success(),
            "{sql}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(String::from_utf8(output.stdout)?.replace(&self.at("etc"), CONFIG))
    }

    fn save(&self) -> Result<()> {
        self.left.set(self.left.get().checked_sub(1).context("no power")?);
        Ok(())
    }
}

impl Drop for Cluster {
    fn drop(&mut self) {
        let _ = self.program("pg_ctl", &["stop", "-m", "immediate", "-D", &self.at("etc")]);
    }
}

impl Host for Cluster {
    fn config(&self, path: &str) -> Result<Option<String>> {
        Ok(fs::read_to_string(path.replace("/var/lib/sokmo", &self.at("sokmo"))).ok())
    }

    fn run(&self, program: &str, args: &[&str], input: &[u8], _: &[i32]) -> Result<String> {
        match program {
            "/usr/sbin/ip" => return Ok(r#"[{"addr_info":[{"local":"10.8.2.8"}]}]"#.into()),
            "/usr/bin/pg_lsclusters" => return Ok("18 main 5432 online postgres".into()),
            "/usr/bin/pg_ctlcluster" => {
                ensure!(args == ["18", "main", "reload"]);
                return self.sql("SELECT pg_reload_conf()");
            }
            _ => {}
        }
        let input = std::str::from_utf8(input)?;
        if args.contains(&"pg-tls") {
            let args: Vec<_> = args
                .iter()
                .map(|arg| arg.replace("/var/lib/sokmo", &self.at("sokmo")))
                .collect();
            return Ok(String::from_utf8(Command::new("/bin/sh").args(args).output()?.stdout)?);
        } else if args.contains(&"pg-pair") {
            let args = args[4..].iter().map(|arg| {
                arg.replace(CONFIG, &self.at("etc"))
                    .replace("/usr/lib/postgresql/18/bin", &self.bin)
            });
            let output = Command::new("/bin/sh").args(args).output()?;
            return Ok(String::from_utf8(output.stdout)?);
        } else if args.contains(&"pg-config") {
            let path = self.at(&format!("etc/{}", args[9]));
            if args[8] == "read" {
                let text = fs::read_to_string(&path).map(|text| text.replace(&self.at("etc"), CONFIG));
                return Ok(text.map_or(String::new(), |text| format!("+{text}")));
            }
            self.save()?;
            if args[8] == "remove" {
                crate::host::remove(&path)?;
                return Ok(String::new());
            }
            crate::host::replace(&path, input.replace(CONFIG, &self.at("etc")).as_bytes(), 0o600)?;
        } else {
            let mut said = String::new();
            for sql in input.split_inclusive(';').filter(|sql| !sql.trim().is_empty()) {
                if sql.contains("ALTER SYSTEM") {
                    self.save()?;
                }
                // A second loopback stands in for the private interface. The cluster trusts local connections.
                let sql = sql.replace("10.8.2.8", "127.0.0.2");
                said += &self.sql(&sql)?.replace("127.0.0.2", "10.8.2.8");
            }
            return Ok(said);
        }
        Ok(String::new())
    }
}

/// The power can go after each file and each setting that is saved.
#[test]
#[ignore = "needs the programs of a PostgreSQL"]
fn a_certificate_setup_that_is_cut_off_leaves_a_postgresql_that_starts() -> Result<()> {
    use crate::system::postgres_config::check_pair;
    ensure!(openssl_3());
    let cluster = Cluster::new()?;
    let auto = cluster.at("data/postgresql.auto.conf");
    let ours = format!("on\n{CONFIG}/pg-server.pem\n{CONFIG}/pg-server.key\n");
    let set = |name: &str, value: &str| format!("ssl_{name}_file = '{value}'\n");
    let names = ["203.0.113.9".to_owned()];
    let before = [
        String::new(),
        // From an older agent: all of it, and only the start.
        set("cert", &cluster.at("etc/pg-server.pem")) + &set("key", &cluster.at("etc/pg-server.key")) + "ssl = 'on'\n",
        set("cert", &cluster.at("etc/pg-server.pem")),
        // From somebody else.
        set("cert", &cluster.at("etc/other.pem")) + &set("key", &cluster.at("etc/other.key")),
        "ssl = 'off'\n".into(),
    ];
    for (case, settings) in before.iter().enumerate() {
        for steps in 0.. {
            for name in ["pg-server.key", "pg-server.pem", TLS] {
                crate::host::remove(&cluster.at(&format!("etc/{name}")))?;
            }
            fs::write(&auto, "")?;
            ensure!(cluster.restart()?, "PostgreSQL does not start by itself");
            fs::write(&auto, settings)?;
            if matches!(case, 1 | 2) {
                cluster.left.set(2);
                let _ = install_tls(&cluster, "18", &names);
                crate::host::remove(&cluster.at(&format!("etc/{TLS}")))?;
            }

            cluster.left.set(steps);
            let done = install_tls(&cluster, "18", &names).is_ok();
            let started = cluster.restart()?;
            // What an older agent left halfway is repaired by the file, not before.
            ensure!(
                started || (case == 2 && steps <= 1),
                "case {case}, cut off after {steps}"
            );
            // Apps that ask for TLS come in at every moment, unless somebody had turned it off.
            ensure!(
                !started || case == 4 || cluster.sql("SHOW ssl")? == "on\n",
                "case {case}, cut off after {steps}: no TLS"
            );
            ensure!(
                check_pair(&cluster, "18").is_ok() == started,
                "case {case}, {steps}: the check is wrong"
            );
            if !started {
                continue;
            }
            cluster.left.set(usize::MAX);
            install_tls(&cluster, "18", &names)?;
            check_pair(&cluster, "18")?;
            ensure!(
                !install_tls(&cluster, "18", &names)?.1,
                "it changes something each time"
            );
            if done {
                let settings = "SHOW ssl; SHOW ssl_cert_file; SHOW ssl_key_file";
                ensure!(cluster.restart()? && cluster.sql(settings)? == ours);
                println!("case {case}: {steps} steps");
                break;
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "needs the programs of a PostgreSQL"]
fn the_addresses_after_the_next_start_come_from_the_files() -> Result<()> {
    let cluster = Cluster::new()?;
    ensure!(cluster.restart()?);
    let conf = cluster.at("etc/postgresql.conf");
    let whole = fs::read_to_string(&conf)?;
    let line = "listen_addresses = '127.0.0.1'\n";
    ensure!(whole.contains(line));
    let next = || cluster.sql(NEXT_ADDRESSES);
    assert_eq!(next()?, "127.0.0.1\n");
    // Somebody took the setting away, and PostgreSQL still runs with it.
    fs::write(&conf, whole.replace(line, ""))?;
    assert_eq!(next()?, "localhost\n");
    cluster.sql("ALTER SYSTEM SET listen_addresses = 'localhost,203.0.113.9'")?;
    assert_eq!(next()?, "localhost,203.0.113.9\n");
    // A mistake hides what the files have. The running setting cannot stand in for them.
    fs::write(&conf, whole.replace(line, "listen_addresses 'x' = y\n"))?;
    assert_eq!(next()?, "");
    assert!(listeners(&cluster, NEXT_ADDRESSES).is_err());
    // PostgreSQL goes on without a file that it cannot open, and names neither the file nor a setting.
    fs::write(&conf, &whole)?;
    let away = format!("{conf}.away");
    fs::rename(&conf, &away)?;
    assert_eq!(next()?, "");
    fs::rename(&away, &conf)?;
    assert_eq!(next()?, "localhost,203.0.113.9\n");
    Ok(())
}

/// PostgreSQL reads the files of `conf.d` by their names, and the last one wins.
#[test]
#[ignore = "needs the programs of a PostgreSQL"]
fn a_later_file_with_another_certificate_stops_the_setup_before_it_changes_anything() -> Result<()> {
    ensure!(openssl_3());
    let cluster = Cluster::new()?;
    let names = ["203.0.113.9".to_owned()];
    let (later, tls) = (
        cluster.at("etc/conf.d/99-local.conf"),
        cluster.at(&format!("etc/{TLS}")),
    );
    fs::write(&later, format!("ssl_cert_file = '{}'\n", cluster.at("etc/own.pem")))?;
    ensure!(cluster.restart()?);
    cluster.left.set(usize::MAX);
    let error = install_tls(&cluster, "18", &names).err().context("it went on")?;
    assert!(error.to_string().contains("conf.d/99-local.conf"), "{error}");
    assert!(!fs::exists(&tls)? && cluster.restart()?);
    assert_eq!(cluster.sql("SHOW ssl")?, "on\n");

    // A key with a password, which only PostgreSQL knows: nobody else can tell whether it is the right one.
    let (key, locked) = (cluster.at("etc/own.key"), cluster.at("etc/locked.key"));
    let status = Command::new("openssl")
        .args([
            "pkcs8",
            "-topk8",
            "-passout",
            "pass:planted",
            "-in",
            &key,
            "-out",
            &locked,
        ])
        .status()?;
    ensure!(status.success());
    fs::write(&later, format!("ssl_key_file = '{locked}'\n"))?;
    let error = crate::system::postgres_config::check_pair(&cluster, "18").err();
    assert!(
        error
            .context("it was let through")?
            .to_string()
            .contains("has a password")
    );

    // One that wants the same is none of our business.
    fs::write(&later, "ssl = yes\n")?;
    install_tls(&cluster, "18", &names)?;
    assert!(fs::exists(&tls)? && cluster.restart()?);
    Ok(())
}

#[test]
fn site_trust_file_is_public_and_rejects_a_leaf_or_extra_data() -> Result<()> {
    if !openssl_3() {
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    let path = dir.path();
    let status = Command::new("/bin/sh")
        .args(["-c", ISSUE, "pg-tls"])
        .arg(path)
        .args(["pg-server", "203.0.113.9"])
        .status()?;
    ensure!(status.success());
    let ca = fs::read_to_string(path.join("pg-ca.pem"))?;
    for bad in [
        format!("{ca}{ca}"),
        format!("{ca}extra"),
        fs::read_to_string(path.join("pg-ca.key"))?,
    ] {
        assert!(!sokmo_engine::agent::valid_postgres_ca(&bad));
    }
    for (input, success) in [("pg-ca.pem", true), ("pg-server.pem", false)] {
        let result = Command::new("/bin/sh")
            .args(["-c", sokmo_engine::agent::INSTALL_DATABASE_CA, "pg-ca"])
            .arg(path)
            .arg("pg-ca.pem")
            .stdin(fs::File::open(path.join(input))?)
            .status()?;
        assert_eq!(result.success(), success);
        let installed = path.join("shared/pg-ca.pem");
        assert_eq!(fs::read_to_string(&installed)?, ca);
        assert_eq!(fs::metadata(installed)?.permissions().mode() & 0o777, 0o644);
    }
    Ok(())
}

#[test]
fn certificates_cover_both_ips_and_only_the_leaf_renews() -> Result<()> {
    if !openssl_3() {
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    let path = dir.path();
    let issue = |script: &str| -> Result<()> {
        let status = Command::new("/bin/sh")
            .args(["-c", script, "pg-tls"])
            .arg(path)
            .args(["pg-server", "2001:db8::9", "10.8.2.8"])
            .status()?;
        ensure!(status.success());
        Ok(())
    };
    let read = |name: &str| fs::read_to_string(path.join(name));
    // Use real short-lived leaves on either side of the 90-day threshold.
    issue(&ISSUE.replace("-days 730", "-days 91"))?;
    let ca = read("pg-ca.pem")?;
    let leaf = read("pg-server.pem")?;
    assert!(sokmo_engine::agent::valid_postgres_ca(&ca));
    for name in ["pg-ca.key", "pg-server.key", "pg-ca.pem", "pg-server.pem"] {
        assert_eq!(fs::metadata(path.join(name))?.permissions().mode() & 0o777, 0o600);
    }
    issue(ISSUE)?;
    assert_eq!(leaf, read("pg-server.pem")?);
    for (ip, expected) in [("2001:db8::9", true), ("10.8.2.8", true), ("10.8.2.9", false)] {
        let output = Command::new("openssl")
            .current_dir(path)
            .args(["verify", "-CAfile", "pg-ca.pem", "-verify_ip", ip, "pg-server.pem"])
            .output()?;
        assert_eq!(output.status.success(), expected);
    }
    for name in ["pg-server.pem", "pg-server.old"] {
        fs::remove_file(path.join(name))?;
    }
    issue(&ISSUE.replace("-days 730", "-days 89"))?;
    assert_eq!(read("pg-server.old")?, "\n");
    fs::remove_file(path.join("pg-server.old"))?;
    let expiring = read("pg-server.pem")?;
    issue(ISSUE)?;
    let renewed = read("pg-server.pem")?;
    assert_ne!(expiring, renewed);
    // The end of the one that the program may still show, until somebody saw the new one.
    let old = read("pg-server.old")?;
    assert!(old.starts_with("notAfter=") && old.ends_with(" GMT\n"), "{old}");
    issue(ISSUE)?;
    assert_eq!(renewed, read("pg-server.pem")?);
    assert_eq!(ca, read("pg-ca.pem")?);
    for (cert, days) in [("pg-server.pem", 730), ("pg-ca.pem", 3650)] {
        for (offset, ok) in [(-1, true), (1, false)] {
            let output = Command::new("openssl")
                .current_dir(path)
                .args([
                    "x509",
                    "-in",
                    cert,
                    "-noout",
                    "-checkend",
                    &((days + offset) * 86400).to_string(),
                ])
                .output()?;
            assert_eq!(output.status.success(), ok);
        }
    }
    Ok(())
}

#[test]
fn a_certificate_that_cannot_be_made_says_why() -> Result<()> {
    if !openssl_3() {
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    let path = dir.path();
    let issue = || -> Result<String> {
        let output = Command::new("/bin/sh")
            .args(["-c", ISSUE, "pg-tls"])
            .arg(path)
            .args(["pg-server", "203.0.113.9"])
            .output()?;
        assert!(output.stderr.is_empty());
        Ok(String::from_utf8(output.stdout)?)
    };
    assert!(issue()?.ends_with("done\n"));
    assert_eq!(issue()?, "done\n");
    fs::write(path.join("pg-server.pem"), "damaged")?;
    fs::write(path.join("pg-ca.key"), "damaged")?;
    let said = issue()?;
    assert!(
        !said.contains("done") && said.lines().next().unwrap().contains("pg-ca.key"),
        "{said}"
    );
    fs::remove_file(path.join("pg-ca.key"))?;
    assert!(issue()?.starts_with("The private key of the server's own authority is missing ("));
    Ok(())
}

#[test]
#[ignore = "needs the programs of a PostgreSQL"]
fn configure_preserves_the_last_listener_and_respects_file_errors() -> Result<()> {
    let cluster = Cluster::new()?;
    ensure!(cluster.restart()?);
    fs::write(
        cluster.at("sokmo/databases.json"),
        r#"[{"site":{"name":"shop","owner":"owner-shop"},
        "source":"10.8.1.4","address":"10.8.2.8","public":false,"access":"Active"}]"#,
    )?;
    let override_file = cluster.at("etc/conf.d/99-local.conf");
    fs::write(&override_file, "listen_addresses = 'localhost,127.0.0.1'\n")?;
    cluster.left.set(1);
    configure(&cluster)?;
    assert_eq!(cluster.sql(NEXT_ADDRESSES)?, "localhost,127.0.0.1,127.0.0.2\n");
    assert_eq!(cluster.sql("SHOW listen_addresses")?, "127.0.0.1\n");
    cluster.sql("ALTER SYSTEM SET listen_addresses = '127.0.0.1,localhost'")?;
    cluster.left.set(1);
    configure(&cluster)?;
    configure(&cluster)?;
    assert_eq!(cluster.left.get(), 0);
    ensure!(cluster.restart()?);
    assert_eq!(cluster.sql("SHOW listen_addresses")?, "127.0.0.1,localhost,127.0.0.2\n");
    ensure!(cluster.program(
        "psql",
        &[
            "-Xw",
            "-h",
            "127.0.0.2",
            "-p",
            &cluster.port,
            "-U",
            "postgres",
            "-c",
            "SELECT 1"
        ]
    )?);
    cluster.sql("ALTER SYSTEM SET listen_addresses = 'localhost'")?;
    fs::write(override_file, "listen_addresses 'x' = y\n")?;
    cluster.left.set(1);
    assert!(configure(&cluster).is_err());
    assert_eq!(cluster.left.get(), 1);
    Ok(())
}

mod reuse;
