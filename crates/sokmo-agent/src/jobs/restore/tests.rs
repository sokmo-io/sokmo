//! The tests marked `ignore` restore real dumps. They need a PostgreSQL whose superuser is the current
//! user, and its programs: `SOKMO_TEST_PG_BIN=/usr/lib/postgresql/18/bin cargo test -p sokmo-agent -- --ignored`.

use std::cell::{Cell, RefCell};
use std::io::{BufRead, BufReader};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use age_core::format::{FileKey, Stanza};
use age_core::secrecy::ExposeSecret;
use sokmo_engine::job::{JobKind, JobOutput, JobState};
use sokmo_engine::restore::{Copy, copy_name};

use super::*;

const LIST: &str = "\
;
; Archive created at 2026-12-23 04:05:06 UTC
;     dbname: shop
;     TOC Entries: 9
;     Compression: zstd
;     Dumped from database version: 18.1 (Ubuntu 18.1-1.pgdg24.04+1)
;     Dumped by pg_dump version: 18.1 (Ubuntu 18.1-1.pgdg24.04+1)
;
;
; Selected TOC Entries:
;
2; 3079 16386 EXTENSION - pg_trgm\x20
3441; 0 0 COMMENT - EXTENSION pg_trgm\x20
3; 3079 16400 EXTENSION - uuid-ossp\x20
3442; 0 0 COMMENT - EXTENSION \"uuid-ossp\"\x20
219; 1259 16470 TABLE public users shop
220; 1259 16480 SEQUENCE public users_id_seq shop
3443; 0 0 COMMENT public TABLE users shop
221; 1259 16490 TABLE app TABLE DATA shop
3430; 0 16470 TABLE DATA public users shop
3431; 0 16490 TABLE DATA app TABLE DATA shop
3280; 1259 16500 INDEX public users_email_index shop
3281; 0 16501 TABLE ATTACH public visits_2026 shop
";

#[test]
fn the_list_tells_tables_from_their_data() {
    let read = contents(LIST);
    assert_eq!(read.postgres, Some(18));
    assert_eq!(read.tables, 2);
    assert_eq!(read.extensions, ["pg_trgm", "uuid-ossp"]);
    assert_eq!(contents(""), Contents::default());
    for name in ["", "a b", "x\"", "x'", &"a".repeat(64)] {
        assert!(!is_extension(name), "{name}");
    }
}

#[test]
fn a_list_can_leave_an_extension_and_its_comment_out() {
    let left = without(LIST, &["uuid-ossp".into()]);
    assert!(!left.contains("uuid-ossp") && left.contains("EXTENSION - pg_trgm"));
    assert_eq!(left.lines().count(), LIST.lines().count() - 2);
}

/// What storage does with one request, in order. After the list it gives everything.
#[derive(Clone, Copy)]
pub enum Act {
    Give,
    Answer(u16),
    /// Sends this many bytes and hangs up.
    HangUp(usize),
}

pub struct Storage {
    pub url: String,
    /// The first byte each request asked for.
    asked: Arc<Mutex<Vec<usize>>>,
}

impl Storage {
    pub fn new(object: Vec<u8>, acts: impl IntoIterator<Item = Act, IntoIter: Send + 'static>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/acme/x.age?planted", listener.local_addr().unwrap());
        let asked = Arc::<Mutex<Vec<usize>>>::default();
        let (seen, mut acts) = (asked.clone(), acts.into_iter());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                serve(stream.unwrap(), acts.next().unwrap_or(Act::Give), &object, &seen);
            }
        });
        Self { url, asked }
    }
}

fn serve(mut stream: TcpStream, act: Act, object: &[u8], asked: &Mutex<Vec<usize>>) {
    let mut from = 0;
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        if let Some(range) = line.trim().strip_prefix("Range: bytes=") {
            from = range.trim_end_matches('-').parse().unwrap();
        }
        if line.trim().is_empty() {
            break;
        }
    }
    asked.lock().unwrap().push(from);
    let rest = &object[from..];
    let (status, body) = match act {
        Act::Answer(status) => (status, &b""[..]),
        Act::HangUp(bytes) => (200, &rest[..bytes.min(rest.len())]),
        Act::Give => (200, rest),
    };
    let status = if status == 200 && from > 0 { 206 } else { status };
    let length = if matches!(act, Act::Answer(_)) { 0 } else { rest.len() };
    let range = format!("Content-Range: bytes {from}-{}/{}\r\n", object.len() - 1, object.len());
    let _ = write!(
        stream,
        "HTTP/1.1 {status} x\r\n{}Content-Length: {length}\r\nConnection: close\r\n\r\n",
        if from > 0 { &range } else { "" }
    );
    let _ = stream.write_all(body);
}

/// Hands out the key of the file, as the panel does.
struct Spy<'a>(&'a age::x25519::Identity, RefCell<String>);

impl age::Identity for Spy<'_> {
    fn unwrap_stanza(&self, stanza: &Stanza) -> Option<Result<FileKey, age::DecryptError>> {
        let key = age::Identity::unwrap_stanza(self.0, stanza)?;
        if let Ok(key) = &key {
            *self.1.borrow_mut() = key.expose_secret().iter().map(|byte| format!("{byte:02x}")).collect();
        }
        Some(key)
    }
}

#[expect(deprecated)]
pub fn seal(plain: &[u8]) -> (Vec<u8>, String) {
    let team = age::x25519::Identity::generate();
    let recipient = team.to_public();
    let mut sealed = Vec::new();
    let encryptor = age::Encryptor::with_recipients(std::iter::once(&recipient as _)).unwrap();
    let mut writer = encryptor.wrap_output(&mut sealed).unwrap();
    writer.write_all(plain).unwrap();
    writer.finish().unwrap();
    let key = file_key(&team, &sealed);
    (sealed, key)
}

/// What the panel gives to the server that reads the object.
pub fn file_key(team: &age::x25519::Identity, sealed: &[u8]) -> String {
    let spy = Spy(team, RefCell::default());
    let opened = age::Decryptor::new(sealed).unwrap();
    opened.decrypt(std::iter::once(&spy as _)).unwrap();
    spy.1.into_inner()
}

pub fn download(url: &str, bytes: usize, file_key: &str) -> Download {
    Download {
        url: url.into(),
        bytes: bytes as u64,
        file_key: file_key.into(),
    }
}

/// Reads an object to its end and returns what it held, or why not.
fn read(object: &[u8], key: &str, claimed: usize, acts: Vec<Act>) -> (Result<Vec<u8>, JobProblem>, Vec<usize>) {
    let storage = Storage::new(object.to_vec(), acts);
    let download = download(&storage.url, claimed, key);
    let got = Got::default();
    let object = Object::new(&download, &got).waiting(&[0, 0]);
    let result = open(object, download.key().unwrap()).and_then(|mut plain| {
        let mut all = Vec::new();
        match plain.read_to_end(&mut all) {
            Ok(_) => Ok(all),
            Err(_) => Err(got.problem.get().unwrap_or(JobProblem::BackupDamaged)),
        }
    });
    let asked = storage.asked.lock().unwrap().clone();
    (result, asked)
}

#[test]
fn a_broken_download_goes_on_where_it_was() {
    let plain: Vec<u8> = (0..300_000_u32).map(|n| (n % 251) as u8).collect();
    let (object, key) = seal(&plain);
    let whole = object.len();
    let acts = vec![Act::HangUp(100_000), Act::Answer(503), Act::HangUp(50_000)];
    let (result, asked) = read(&object, &key, whole, acts);
    assert!(result == Ok(plain));
    assert_eq!(asked, [0, 100_000, 100_000, 150_000]);

    let (result, asked) = read(&object, &key, whole, vec![Act::Answer(503); 3]);
    assert_eq!((result, asked.len()), (Err(JobProblem::DownloadFailed), 3));
    for status in [301, 403, 404] {
        let (result, asked) = read(&object, &key, whole, vec![Act::Answer(status)]);
        assert_eq!((result, asked.len()), (Err(JobProblem::DownloadRefused), 1), "{status}");
    }
}

#[test]
fn a_file_that_is_cut_off_or_changed_or_for_another_key_is_never_whole() {
    let (object, key) = seal(&vec![7; 200_000]);
    let whole = object.len();
    let damaged = |object: &[u8], claimed: usize| read(object, &key, claimed, vec![]).0;
    assert_eq!(damaged(&object[..whole / 2], whole), Err(JobProblem::BackupDamaged));
    // Also when the panel believes that the shorter file is all of it.
    for cut in [whole - 1, whole / 2, 300, 40] {
        assert_eq!(damaged(&object[..cut], cut), Err(JobProblem::BackupDamaged), "{cut}");
    }
    // One byte in every part of the file, down to the last one.
    for from_the_end in (1..200_000).step_by(9_973) {
        let mut changed = object.clone();
        changed[whole - from_the_end] ^= 1;
        assert_eq!(
            damaged(&changed, whole),
            Err(JobProblem::BackupDamaged),
            "{from_the_end}"
        );
    }
    let other = "0a".repeat(16);
    assert_eq!(read(&object, &other, whole, vec![]).0, Err(JobProblem::BackupKey));
}

struct Disk(Cell<u64>);

impl Host for Disk {
    fn run(&self, program: &str, _: &[&str], _: &[u8], _: &[i32]) -> Result<String> {
        assert_eq!(program, "/usr/bin/df");
        let free = self.0.get();
        self.0.set(free.saturating_sub(RESERVE));
        Ok(format!("Avail\n{free}\n"))
    }
}

fn restore_with(program: &str, disk: &Disk, status: &mut JobStatus) -> Option<JobProblem> {
    let child = Command::new("/usr/bin/perl")
        .args(["-e", program])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id().to_string();
    let data = vec![b'x'; 1024 * 1024];
    let (head, mut rest) = data.split_at(64 * 1024);
    let got = Got::default();
    let problem = feed(disk, child, status, &got, "/", &mut |_| Ok(()), |stdin| {
        send(stdin, head, &mut rest, &got)
    })
    .unwrap();
    let there = Command::new("/bin/kill").args(["-0", &pid]).output().unwrap();
    assert!(!there.status.success(), "the program goes on without us");
    problem
}

#[test]
fn a_restore_reads_messages_before_the_program_takes_any_data() {
    let program = r#"alarm 5; print STDERR "w" x 1048576; local $/; die unless <STDIN> eq "x" x 1048576;"#;
    assert_eq!(
        restore_with(program, &Disk(Cell::new(u64::MAX)), &mut status("test")),
        None
    );
}

#[test]
fn a_restore_uses_the_first_64_kb_of_messages_when_the_program_ends_early() {
    let disk = Disk(Cell::new(u64::MAX));
    let early = r#"alarm 5; print STDERR "No space left on device", "w" x 1048576; exit 1;"#;
    let late = r#"alarm 5; print STDERR "w" x 65536, "No space left on device"; exit 1;"#;
    assert_eq!(
        restore_with(early, &disk, &mut status("test")),
        Some(JobProblem::DiskSpace)
    );
    assert_eq!(
        restore_with(late, &disk, &mut status("test")),
        Some(JobProblem::RestoreFailed)
    );
}

#[test]
fn a_restore_stops_for_disk_space_while_the_program_takes_no_data() {
    let mut status = status("test");
    let disk = Disk(Cell::new(RESERVE + 1));
    let started = Instant::now();
    let problem = restore_with("sleep 16", &disk, &mut status);
    assert_eq!(problem, Some(JobProblem::DiskSpace));
    assert_eq!(
        status.space,
        Some(Space {
            needed: RESERVE,
            free: 1
        })
    );
    // It looked twice, and not all the time.
    assert!((2 * PROGRESS..3 * PROGRESS).contains(&started.elapsed()));
}

/// The current user's PostgreSQL in place of a server.
struct Local {
    bin: String,
    port: u16,
    /// What `df` says, when the test says so.
    free: Cell<Option<u64>>,
    /// What systemd says about the unit of the job.
    unit: Cell<&'static str>,
}

impl Local {
    /// What the programs of PostgreSQL need to reach one that a test started for itself.
    fn reach(&self) -> Vec<String> {
        if self.port == 5432 {
            return Vec::new();
        }
        vec!["--host=127.0.0.1".into(), format!("--port={}", self.port)]
    }
}

impl Host for Local {
    fn run(&self, program: &str, args: &[&str], input: &[u8], allowed: &[i32]) -> Result<String> {
        match program {
            "/usr/bin/timeout" => self.run(args[2], &args[3..], input, allowed),
            "/usr/bin/df" => Ok(format!("Avail\n{}\n", self.free.get().unwrap_or(u64::MAX / 2))),
            crate::SYSTEMCTL => Ok(format!("{}\n", self.unit.get())),
            "/usr/sbin/runuser" => {
                let program = args[3].replace("/usr/bin", &self.bin);
                let reach = self.reach();
                // The last one counts, and the agent names the port too.
                let (last, rest) = args[4..].split_last().context("no database")?;
                let args: Vec<_> = rest.iter().copied().take(rest.len() - 1).collect();
                let args = [args, reach.iter().map(String::as_str).collect(), vec!["-d", last]].concat();
                crate::host::System.run(&program, &args, input, allowed)
            }
            _ => anyhow::bail!("unexpected {program}"),
        }
    }
}

/// A PostgreSQL that does what it is asked, and loses the answer to a switch. After that it says each
/// time whether the switch happened, or nothing at all.
struct Losing {
    /// It is down before the switch begins.
    down: bool,
    says: RefCell<Vec<Option<bool>>>,
    heard: RefCell<Vec<&'static str>>,
    /// A session of the switch that does not end, such as one that still writes its commit to a slow disk.
    stuck: bool,
}

impl Host for Losing {
    fn run(&self, _: &str, args: &[&str], input: &[u8], _: &[i32]) -> Result<String> {
        let sql = String::from_utf8_lossy(input);
        ensure!(!self.down, "PostgreSQL is down");
        if sql.contains("REVOKE INSERT, UPDATE, DELETE") {
            assert!(sql.contains("REVOKE USAGE ON SEQUENCES") && sql.contains("GRANT CONNECT"));
            self.heard.borrow_mut().push("read");
        } else if sql.contains("GRANT INSERT, UPDATE, DELETE") {
            assert!(!sql.contains("GRANT CONNECT"));
            let (close, rights) = sql.split_once("pg_terminate_backend").unwrap();
            assert!(close.contains("REVOKE CONNECT") && close.contains("COMMIT;"));
            assert!(rights.contains("GRANT INSERT"));
            self.heard.borrow_mut().push("rights");
            assert_eq!(
                args.last().copied(),
                Some(safely("shop_restored_20261223_040506").as_str())
            );
            return Ok("prepared".into());
        }
        if sql.contains(" RENAME TO ") {
            let gate = sql.split_once("RENAME TO").unwrap().1.split_once("COMMIT;").unwrap().0;
            assert!(gate.contains("REVOKE CONNECT ON DATABASE") && gate.contains("GRANT CONNECT ON DATABASE"));
            assert!(gate.contains("sokmo:owner-1:login:"));
            self.heard.borrow_mut().push("switch");
            anyhow::bail!("server closed the connection unexpectedly");
        } else if sql.starts_with("SELECT live.oid, copy.oid") {
            self.heard.borrow_mut().push("oids");
            return Ok("16384|16385\n".into());
        } else if sql.starts_with("SELECT pg_terminate_backend") {
            self.heard.borrow_mut().push("end");
            return Ok(if self.stuck { "f\n1\n" } else { "t\n0\n" }.into());
        } else if sql.starts_with("SELECT count(*) FROM pg_database WHERE shobj_description") {
            self.heard.borrow_mut().push("ask");
            let happened = self.says.borrow_mut().remove(0).context("PostgreSQL is not up yet")?;
            return Ok(format!("{}\n", u8::from(happened)));
        } else if sql.starts_with("SELECT count(*)") {
            return Ok("1\n".into());
        }
        Ok(String::new())
    }
}

/// The names can have changed although the answer never came, so the next try waits for the truth.
#[test]
fn a_switch_whose_answer_is_lost_is_not_tried_again_before_postgresql_says_what_happened() {
    const ROUND: [&str; 3] = ["switch", "end", "ask"];
    let failed = Some(Some(JobProblem::SwitchFailed));
    for (says, stuck, down, result, heard) in [
        (vec![Some(true)], false, false, Some(None), ROUND.to_vec()),
        (vec![None], false, false, None, ROUND.to_vec()),
        (vec![Some(false), None], false, false, None, ROUND.repeat(2)),
        (vec![Some(false); 3], false, false, failed, ROUND.repeat(3)),
        // While it still works on the switch, the mark that is not there yet says nothing.
        (vec![Some(false); 3], true, false, None, ROUND[..2].to_vec()),
        // Before the first try there is nothing to find out.
        (vec![], false, true, failed, vec![]),
    ] {
        let host = Losing {
            down,
            says: RefCell::new(says),
            heard: RefCell::default(),
            stuck,
        };
        let database = DatabaseIdentity {
            name: "shop".into(),
            owner: "owner-1".into(),
            kind: Default::default(),
        };
        let restore = Restore {
            host: &host,
            programs: Programs {
                prefix: ["/bin/sh", "-c", "cat > /dev/null"].map(Into::into).into(),
                ..Programs::of("18")
            },
            version: 18,
            id: "019b4d3c-7a00-7c3e-9b1a-0123456789ab",
            database: &database,
        };
        let copies = NAMES.map(|time| copy_name("shop", Copy::Restored, time));
        assert_eq!(restore.switch(&copies[0], &copies[1]).ok(), result);
        let mut expected = heard;
        if !down {
            expected.splice(0..0, ["oids", "rights"]);
            if result.is_some() {
                expected.push("read");
            }
        }
        assert_eq!(*host.heard.borrow(), expected);
    }
}

struct Fixture {
    host: Local,
    /// The major version of the server.
    version: u16,
    database: DatabaseIdentity,
    id: String,
}

const NAMES: [&str; 2] = ["20261223_040506", "20261223_040507"];

impl Fixture {
    fn new(name: &str) -> Self {
        // A computer with a PostgreSQL of its own gives these tests another one.
        let port = std::env::var("SOKMO_TEST_PG_PORT").map_or(5432, |port| port.parse().unwrap());
        Self::on(port, name, "")
    }

    /// A site's role and database, with the kinds of things a Laravel app has.
    fn on(port: u16, name: &str, like: &str) -> Self {
        // The working folder has the name of the ID, and the tests run at the same time.
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let bin = std::env::var("SOKMO_TEST_PG_BIN").expect("SOKMO_TEST_PG_BIN");
        let host = Local {
            bin,
            port,
            free: Cell::new(None),
            unit: Cell::new("inactive"),
        };
        let version = query(&host, "postgres", "SHOW server_version_num;").unwrap();
        let fixture = Self {
            host,
            version: (version.trim().parse::<u32>().unwrap() / 10_000) as u16,
            database: DatabaseIdentity {
                name: format!("sokmo_5r_{name}"),
                // Every site has its own, and the tests share one server.
                owner: format!("owner-{}", name.replace('_', "-")),
                kind: Default::default(),
            },
            id: format!(
                "019b4d3c-7a00-7c3e-9b1a-{:08x}{:04x}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ),
        };
        fixture.remove();
        let DatabaseIdentity { name, owner, .. } = &fixture.database;
        fixture.sql(
            "postgres",
            &format!(
                "CREATE ROLE \"{name}\" LOGIN; COMMENT ON ROLE \"{name}\" IS 'sokmo:{owner}';
                 CREATE DATABASE \"{name}\" OWNER \"{name}\"{like};
                 ALTER DATABASE \"{name}\" SET timezone = 'Asia/Kuala_Lumpur';
                 ALTER DATABASE \"{name}\" SET search_path = public, \"Odd, name\";
                 ALTER ROLE \"{name}\" IN DATABASE \"{name}\" SET statement_timeout = '45s';"
            ),
        );
        fixture.sql(
            name,
            &format!(
                "SET SESSION AUTHORIZATION \"{name}\";
                 CREATE EXTENSION pg_trgm;
                 CREATE SCHEMA app;
                 CREATE TABLE users (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, email text NOT NULL UNIQUE);
                 CREATE INDEX users_email_trgm ON users USING gin (email gin_trgm_ops);
                 COMMENT ON TABLE users IS 'People';
                 CREATE TABLE app.\"TABLE DATA\" (user_id bigint REFERENCES users, body text);
                 CREATE TABLE visits (at date NOT NULL) PARTITION BY RANGE (at);
                 CREATE TABLE visits_2026 PARTITION OF visits FOR VALUES FROM ('2026-01-01') TO ('2027-01-01');
                 CREATE VIEW names AS SELECT email FROM users;
                 INSERT INTO users (email) SELECT 'user' || n || '@example.com' FROM generate_series(1, 20000) n;
                 INSERT INTO app.\"TABLE DATA\" SELECT id, md5(id::text) || md5(random()::text) FROM users;
                 INSERT INTO visits SELECT DATE '2026-01-01' + n FROM generate_series(0, 9) n;"
            ),
        );
        fixture
    }

    /// As anybody would ask it, with the settings of the database.
    fn sql(&self, database: &str, sql: &str) -> String {
        let reach = self.host.reach();
        let mut args = vec!["-XAtqw", "-v", "ON_ERROR_STOP=1", "-d", database];
        args.extend(reach.iter().map(String::as_str));
        let psql = format!("{}/psql", self.host.bin);
        let said = crate::host::System.run(&psql, &args, sql.as_bytes(), &[0]);
        said.unwrap().trim().to_owned()
    }

    fn remove(&self) {
        let name = &self.database.name;
        clean(&self.host, &self.id, Cleanup::Unit).unwrap();
        self.sql(
            "postgres",
            &format!(
                "SELECT format('DROP DATABASE %I WITH (FORCE)', datname) FROM pg_database d JOIN pg_roles r ON r.oid = datdba
                 WHERE starts_with(datname, '{name}') OR rolname = '{name}' \\gexec\n\
                 SELECT format('DROP ROLE %I', l.rolname) FROM pg_auth_members m JOIN pg_roles l ON l.oid = m.member
                 JOIN pg_roles r ON r.oid = m.roleid
                 WHERE r.rolname = '{name}' AND starts_with(l.rolname, 'sokmo_restore_') \\gexec\n\
                 DROP ROLE IF EXISTS \"{name}_report\";\n\
                 DROP ROLE IF EXISTS \"{name}\";"
            ),
        );
    }

    fn programs(&self) -> Programs {
        Programs {
            // The switch helper connects directly. OldCluster has no Unix socket.
            prefix: if self.host.port == 5432 {
                Vec::new()
            } else {
                ["/usr/bin/env", "PGHOST=127.0.0.1"].map(Into::into).into()
            },
            bin: self.host.bin.clone(),
            host: "127.0.0.1".into(),
            port: self.host.port,
        }
    }

    fn restore(&self) -> Restore<'_, Local> {
        Restore {
            host: &self.host,
            programs: self.programs(),
            version: self.version,
            id: &self.id,
            database: &self.database,
        }
    }

    fn dump(&self) -> Vec<u8> {
        let mut command = self.programs().command("pg_dump");
        command.arg("--format=custom");
        if self.version > 15 {
            command.arg("--compress=zstd");
        }
        command.args(self.host.reach());
        let output = command.args(["--dbname", &self.database.name]).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        output.stdout
    }

    /// Restores this object. Cleans up after a problem, as the job does.
    fn pour(&self, object: &[u8], key: &str, keep_as: Option<&str>) -> (Option<JobProblem>, JobStatus, Vec<JobStep>) {
        let storage = Storage::new(object.to_vec(), []);
        let download = download(&storage.url, object.len(), key);
        let mut status = status(&self.id);
        let mut steps = Vec::new();
        let problem = self
            .restore()
            .run(&mut status, &download, keep_as, false, &mut |status| {
                if steps.last() != Some(&status.step) {
                    steps.push(status.step);
                }
                Ok(())
            })
            .unwrap();
        if problem.is_some() {
            clean(&self.host, &self.id, Cleanup::Unit).unwrap();
        }
        (problem, status, steps)
    }

    /// Every database and role that this test made or that a restore left.
    fn left(&self) -> Vec<String> {
        let (name, temporary) = (&self.database.name, temporary(&self.id));
        self.sql(
            "postgres",
            &format!(
                "SELECT datname FROM pg_database WHERE starts_with(datname, '{name}') OR datname = '{temporary}'
                 UNION ALL SELECT 'role ' || rolname FROM pg_roles WHERE rolname = '{temporary}' ORDER BY 1;"
            ),
        )
        .lines()
        .map(Into::into)
        .collect()
    }

    fn count(&self, database: &str) -> String {
        self.sql(database, "SELECT count(*) FROM public.users;")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            self.remove();
        }
    }
}

pub fn status(id: &str) -> JobStatus {
    JobStatus {
        id: id.into(),
        kind: JobKind::RestoreDatabase,
        state: JobState::Running,
        step: JobStep::ReadingBackup,
        started_at: 0,
        updated_at: 0,
        finished_at: None,
        bytes: 0,
        postgres: None,
        database: Default::default(),
        release: None,
        unsteady: Vec::new(),
        problem: None,
        missing: Vec::new(),
        health: None,
        old_php: None,
        restored: None,
        space: None,
        in_the_way: None,
        output: JobOutput::default(),
        build: None,
        composer: None,
        redis: None,
        redis_jobs: None,
        release_copy: None,
    }
}

/// A PostgreSQL whose own databases are not in UTF-8, as the package of Ubuntu makes one with `LANG=C`.
struct OldCluster {
    dir: tempfile::TempDir,
    port: u16,
}

impl OldCluster {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut cluster = Self { dir, port: 0 };
        let data = cluster.data();
        cluster.program("initdb", &["-A", "trust", "-N", "--locale=C", "-D", &data]);
        let log = format!("{}/log", cluster.dir.path().display());
        // Another test can take the free port before PostgreSQL does.
        let started = (0..5).any(|_| {
            cluster.port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
            let options = format!(
                "-p {} -c listen_addresses=127.0.0.1 -c unix_socket_directories='' -c fsync=off",
                cluster.port
            );
            Self::works("pg_ctl", &["start", "-w", "-D", &data, "-l", &log, "-o", &options])
        });
        assert!(started, "{}", std::fs::read_to_string(&log).unwrap_or_default());
        cluster
    }

    fn data(&self) -> String {
        format!("{}/data", self.dir.path().display())
    }

    fn program(&self, name: &str, args: &[&str]) {
        assert!(Self::works(name, args), "{name}");
    }

    fn works(name: &str, args: &[&str]) -> bool {
        let bin = std::env::var("SOKMO_TEST_PG_BIN").unwrap_or_default();
        let mut command = Command::new(format!("{bin}/{name}"));
        let done = command.args(args).stdout(Stdio::null()).stderr(Stdio::null()).status();
        done.is_ok_and(|status| status.success())
    }
}

impl Drop for OldCluster {
    fn drop(&mut self) {
        // It may never have started, and a panic here would end every other test.
        Self::works("pg_ctl", &["stop", "-w", "-m", "immediate", "-D", &self.data()]);
    }
}

/// PostgreSQL has three programs that can sort text, and the cluster can use another one than the site's database.
#[test]
#[ignore = "needs the programs of PostgreSQL"]
fn a_restored_database_sorts_like_the_one_it_replaces() {
    let cluster = OldCluster::new();
    let version = Fixture::on(cluster.port, "plain", "").version;
    let swedish = " TEMPLATE template0 ENCODING 'UTF8' LOCALE_PROVIDER icu ICU_LOCALE 'sv-SE'";
    let rules = format!("{swedish} ICU_RULES '&a < g'");
    let builtin = " TEMPLATE template0 ENCODING 'UTF8' LOCALE_PROVIDER builtin BUILTIN_LOCALE 'C.UTF-8'";
    for (since, name, like) in [(15, "icu", swedish), (16, "rules", &rules), (17, "builtin", builtin)] {
        if since > version {
            continue;
        }
        let fixture = Fixture::on(cluster.port, name, like);
        let live = fixture.database.name.clone();
        let (object, key) = seal(&fixture.dump());
        let copy = copy_name(&live, Copy::Restored, NAMES[0]);
        assert_eq!(fixture.pour(&object, &key, Some(&copy)).0, None, "{name}");
        let of = |database: &str| {
            let sql = format!(
                "SELECT jsonb_object_agg(key, value) FROM pg_database d, jsonb_each(to_jsonb(d))
                 WHERE datname = '{database}' AND (key ~ 'locale|locprovider|rules'
                 OR key IN ('encoding', 'datcollate', 'datctype'));"
            );
            fixture.sql("postgres", &sql)
        };
        assert_eq!(of(&copy), of(&live), "{name}");
    }
}

#[test]
#[ignore = "needs the programs of PostgreSQL"]
fn a_test_cluster_that_did_not_start_does_not_end_the_other_tests() {
    let (dir, port) = (tempfile::tempdir().unwrap(), 1);
    drop(OldCluster { dir, port });
}

/// The copy takes the place of the site's database, so it is like that one and not like the cluster. Text that is not
/// UTF-8 can only be in a database that never checked it, and such a backup still has to come back.
#[test]
#[ignore = "needs the programs of PostgreSQL"]
fn a_restored_database_has_the_encoding_of_the_one_it_replaces() {
    let cluster = OldCluster::new();
    let utf8 = " TEMPLATE template0 ENCODING 'UTF8' LOCALE_PROVIDER libc LOCALE 'C.UTF-8'";
    for (name, like, text, encoding) in [
        ("whole", utf8, "'Zo\u{eb}'", "UTF8|C.UTF-8"),
        // One byte that is a letter in Latin-1 and nothing in UTF-8.
        (
            "bytes",
            "",
            "convert_from('Zo\\353'::bytea, 'SQL_ASCII')",
            "SQL_ASCII|C",
        ),
    ] {
        let fixture = Fixture::on(cluster.port, name, like);
        let live = fixture.database.name.clone();
        fixture.sql(&live, &format!("INSERT INTO users (email) VALUES ({text});"));
        let (object, key) = seal(&fixture.dump());
        let copy = copy_name(&live, Copy::Restored, NAMES[0]);
        assert_eq!(fixture.pour(&object, &key, Some(&copy)).0, None, "{name}");
        let of = format!("SELECT pg_encoding_to_char(encoding), datcollate FROM pg_database WHERE datname = '{copy}';");
        assert_eq!(fixture.sql("postgres", &of), encoding);
        let same = "SELECT length(email) FROM users WHERE email LIKE 'Zo%';";
        assert_eq!(fixture.sql(&copy, same), "3");
    }
}

#[test]
#[ignore = "needs a local PostgreSQL"]
fn a_backup_becomes_a_second_database_and_a_switch_can_be_undone() {
    let cluster = OldCluster::new();
    let fixture = Fixture::on(cluster.port, "trip", "");
    let live = fixture.database.name.clone();
    // Its rights are in the dump, which is restored without any.
    let login = format!("{live}_report");
    let new = sokmo_engine::agent::NewDatabaseLogin {
        name: login.clone(),
        access: sokmo_engine::database::LoginAccess::Read,
        password: "OnlyAnExample0123456789abcdefgh".into(),
    };
    logins::add(&fixture.host, &fixture.database, &new).unwrap();
    let people = || {
        let found = crate::copies::execute(&fixture.host, &ask(&fixture.database, None)).unwrap();
        serde_json::to_value(found).unwrap()["logins"].clone()
    };
    assert_eq!(people(), serde_json::json!([login]));
    fixture.sql("postgres", &format!(r#"ALTER ROLE "{login}" NOLOGIN;"#));
    assert_eq!(people(), serde_json::json!([]));
    fixture.sql("postgres", &format!(r#"ALTER ROLE "{login}" LOGIN;"#));
    assert_eq!(people(), serde_json::json!([login]));
    let report = |database: &str| {
        let output = Command::new(format!("{}/psql", fixture.host.bin))
            .args(fixture.host.reach())
            .args(["-XAtq", "-U", &login, "-d", database])
            .args(["-c", "SELECT count(*) FROM users"])
            .env("PGPASSWORD", &new.password)
            .output()
            .unwrap();
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    let copy = restore_for_switch(&fixture);
    let before = copy_name(&live, Copy::Before, NAMES[1]);

    assert_eq!((report(&live), report(&copy)), ("20001".into(), "20000".into()));

    // An app that connects again the moment it is cut off.
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let app = {
        let (stop, bin, live) = (stop.clone(), fixture.host.bin.clone(), live.clone());
        let reach = fixture.host.reach();
        std::thread::spawn(move || {
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = Command::new(format!("{bin}/psql"))
                    .args(&reach)
                    .args(["-XAtqd", &live, "-c", "SELECT pg_sleep(30)"])
                    .stderr(Stdio::null())
                    .status();
            }
        })
    };
    std::thread::sleep(Duration::from_millis(500));
    let restore = fixture.restore();
    assert_eq!(restore.switch(&copy, &before).unwrap(), None);
    assert!(switched(&fixture.host, &fixture.id, Cleanup::Unit).unwrap());
    assert_eq!(
        (fixture.count(&live), fixture.count(&before)),
        ("20000".into(), "20001".into())
    );
    assert_eq!(report(&live), "20000");
    assert_eq!(report(&before), "20001");
    // Settings of the database move with the name.
    let settings = format!("SET SESSION AUTHORIZATION \"{live}\"; SHOW timezone; SHOW search_path;");
    assert_eq!(
        fixture.sql(&live, &settings),
        "Asia/Kuala_Lumpur\npublic, \"Odd, name\""
    );
    let role = format!(
        "SELECT setconfig FROM pg_db_role_setting s JOIN pg_database d ON d.oid = setdatabase
         WHERE datname = '{live}' AND setrole <> 0;"
    );
    assert_eq!(fixture.sql("postgres", &role), "{statement_timeout=45s}");

    assert_eq!(restore.switch(&before, &copy).unwrap(), None);
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    fixture.sql(
        "postgres",
        &format!("SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '{live}';"),
    );
    app.join().unwrap();
    assert_eq!(
        (fixture.count(&live), fixture.count(&copy)),
        ("20001".into(), "20000".into())
    );
    assert_eq!(report(&live), "20001");
    assert_eq!(report(&copy), "20000");
    logins::remove(&fixture.host, &fixture.database, None).unwrap();
    assert_eq!(people(), serde_json::json!([]));
    let roles = format!("SELECT count(*) FROM pg_roles WHERE rolname = '{login}';");
    assert_eq!(fixture.sql("postgres", &roles), "0");

    // The name of the site's database is never a copy, and a copy goes only once.
    assert_eq!(restore.switch(&before, &copy).unwrap(), Some(JobProblem::CopyMissing));
    assert_eq!(restore.remove(&live, None).unwrap(), None);
    assert_eq!(fixture.left(), [live.clone(), copy.clone()]);
    assert_eq!(restore.remove(&copy, None).unwrap(), None);
    assert_eq!(restore.remove(&copy, None).unwrap(), None);
    assert_eq!(fixture.left(), [live]);
}

fn restore_for_switch(fixture: &Fixture) -> String {
    let live = fixture.database.name.clone();
    let (object, key) = seal(&fixture.dump());
    fixture.sql(&live, "INSERT INTO users (email) VALUES ('later@example.com');");
    let copy = copy_name(&live, Copy::Restored, NAMES[0]);

    let (problem, status, steps) = fixture.pour(&object, &key, Some(&copy));
    assert_eq!(problem, None);
    assert_eq!(
        steps,
        [JobStep::RestoringData, JobStep::BuildingIndexes, JobStep::CountingRows]
    );
    let restored = status.restored.unwrap();
    assert_eq!((restored.tables, restored.rows), (4, 40_010));
    assert!(restored.bytes > 1_000_000);
    assert_eq!(
        (status.bytes, status.postgres),
        (object.len() as u64, Some(fixture.version))
    );
    // The site's database is as it was, and the login is gone.
    assert_eq!(fixture.count(&live), "20001");
    assert_eq!(fixture.left(), [live.clone(), copy.clone()]);
    let owners = "SELECT string_agg(DISTINCT tableowner, ',') FROM pg_tables WHERE schemaname IN ('public', 'app');";
    assert_eq!(fixture.sql(&copy, owners), live);
    let comment = "SELECT obj_description('public.users'::regclass);";
    assert_eq!(fixture.sql(&copy, comment), "People");
    let acl = format!("SELECT has_database_privilege('public', '{copy}', 'CONNECT');");
    assert_eq!(fixture.sql("postgres", &acl), "f");
    copy
}

/// The name of the job is how [`end_work`] finds the session, and a time limit of the app is none for a switch.
#[test]
#[ignore = "needs a local PostgreSQL"]
fn a_switch_copies_the_settings_of_the_database_and_does_not_take_them_itself() {
    let fixture = Fixture::new("named");
    let live = &fixture.database.name;
    let copy = format!("{live}_copy");
    fixture.sql(
        "postgres",
        &format!(
            "ALTER DATABASE \"{live}\" SET application_name = 'shop-production';
             ALTER DATABASE \"{live}\" SET statement_timeout = '1ms';
             CREATE DATABASE \"{copy}\" TEMPLATE template0;"
        ),
    );
    let sql = format!(
        "{}BEGIN;\n{}\nSHOW application_name;\nSHOW statement_timeout;\nCOMMIT;\nSHOW application_name;\n",
        named(&fixture.id),
        settings_sql(live, &copy),
    );
    let name = temporary(&fixture.id);
    assert_eq!(fixture.sql("postgres", &sql), format!("{name}\n0\n{name}"));
    let copied = format!(
        "SELECT unnest(setconfig) FROM pg_db_role_setting s JOIN pg_database d ON d.oid = setdatabase
         WHERE datname = '{copy}' AND setrole = 0 ORDER BY 1;"
    );
    assert_eq!(
        fixture.sql("postgres", &copied),
        "TimeZone=Asia/Kuala_Lumpur\napplication_name=shop-production\nsearch_path=public, \"Odd, name\"\nstatement_timeout=1ms"
    );
}

#[test]
#[ignore = "needs a local PostgreSQL"]
fn a_late_switch_helper_leaves_the_new_live_database_alone() {
    let fixture = Fixture::new("late");
    let live = &fixture.database.name;
    let copy = format!("{live}_copy");
    let old = format!("{live}_old");
    fixture.sql("postgres", &format!("CREATE DATABASE \"{copy}\" TEMPLATE template0;"));
    let restore = fixture.restore();
    let oids = restore.switch_oids(&copy).unwrap();
    fixture.sql(
        "postgres",
        &format!(
            "BEGIN;
             ALTER DATABASE \"{live}\" RENAME TO \"{old}\";
             ALTER DATABASE \"{copy}\" RENAME TO \"{live}\";
             COMMIT;"
        ),
    );

    let started = Instant::now();
    let mut closer = restore.close_connections(&oids).unwrap();
    assert_eq!(fixture.sql(live, "SELECT pg_sleep(0.5), 'whole'"), "|whole");
    assert!(closer.wait().unwrap().success());
    assert!(started.elapsed() < Duration::from_secs(2));
}

/// What closes the connections works in one statement, which goes on without the program.
#[test]
#[ignore = "needs a local PostgreSQL"]
fn a_switch_that_is_cut_off_closes_no_more_connections() {
    let fixture = Fixture::new("cut");
    let live = &fixture.database.name;
    let copy = format!("{live}_copy");
    fixture.sql("postgres", &format!("CREATE DATABASE \"{copy}\" TEMPLATE template0;"));
    let restore = fixture.restore();
    let oids = restore.switch_oids(&copy).unwrap();
    let mut closer = restore.close_connections(&oids).unwrap();
    let works = || {
        let sql = format!(
            "SELECT count(*) FROM pg_stat_activity WHERE application_name = '{}' AND state = 'active'",
            temporary(&fixture.id)
        );
        fixture.sql("postgres", &sql)
    };
    let started = std::time::Instant::now();
    while works() != "1" {
        assert!(started.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(20));
    }
    closer.kill().unwrap();
    closer.wait().unwrap();
    assert_eq!(works(), "1");

    end_work(&fixture.host, &fixture.id, Cleanup::Unit).unwrap();
    assert_eq!(works(), "0");
    assert_eq!(fixture.sql(live, "SELECT pg_sleep(0.3), 'whole'"), "|whole");
}

/// PostgreSQL goes on with a statement when the program that asked for it is gone, and nobody sees a new
/// database before it is complete.
#[test]
#[ignore = "needs a local PostgreSQL"]
fn a_restore_that_stops_while_its_database_is_made_leaves_none() {
    let fixture = Fixture::new("stopped");
    let name = temporary(&fixture.id);
    let psql = |sql: &str| {
        Command::new(format!("{}/psql", fixture.host.bin))
            .args(["-XAtqd", "postgres", "-c", sql])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    };
    let wait = |sql: &str, expected: &str| {
        let started = std::time::Instant::now();
        while fixture.sql("postgres", sql) != expected {
            assert!(started.elapsed() < Duration::from_secs(20), "{sql}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    // It keeps the new database from being complete until it is ended.
    let hold = format!("BEGIN; LOCK TABLE pg_database IN SHARE MODE; SELECT pg_sleep(60), '{name} is held'");
    let mut held = psql(&hold);
    let holds = format!(
        "SELECT count(*) FROM pg_stat_activity
         WHERE query LIKE 'BEGIN; LOCK%{name} is held%' AND wait_event = 'PgSleep' AND pid <> pg_backend_pid();"
    );
    wait(&holds, "1");
    let mut made = Command::new(format!("{}/psql", fixture.host.bin))
        .args(["-XAtqd", "postgres", "-c", &named(&fixture.id), "-c"])
        .arg(format!("CREATE DATABASE \"{name}\" TEMPLATE template0"))
        .spawn()
        .unwrap();
    let making = format!(
        "SELECT count(*) FROM pg_stat_activity WHERE query LIKE 'CREATE DATABASE \"{name}\"%' AND pid <> pg_backend_pid();"
    );
    wait(
        &format!("{} AND wait_event_type = 'Lock';", making.trim_end_matches(';')),
        "1",
    );
    made.kill().unwrap();
    made.wait().unwrap();
    assert_eq!(fixture.sql("postgres", &making), "1");

    clean(&fixture.host, &fixture.id, Cleanup::Unit).unwrap();
    assert_eq!(fixture.sql("postgres", &making), "0");
    fixture.sql(
        "postgres",
        &format!(
            "SELECT pg_terminate_backend(pid, 5000) FROM pg_stat_activity
             WHERE query LIKE 'BEGIN; LOCK%{name} is held%' AND pid <> pg_backend_pid();"
        ),
    );
    held.wait().unwrap();
    wait(&making, "0");
    assert_eq!(fixture.left(), [fixture.database.name.as_str()]);
}

/// `SOKMO_TEST_DUMPS` names a folder that is kept while the test runs with one version after the other.
/// Without it, only a backup of the same version is tried.
#[test]
#[ignore = "needs a local PostgreSQL"]
fn a_backup_of_an_older_version_comes_back_and_a_newer_one_does_not() {
    let fixture = Fixture::new("older");
    let mut dumps = vec![(fixture.version, fixture.dump())];
    if let Ok(folder) = std::env::var("SOKMO_TEST_DUMPS") {
        let folder = std::path::Path::new(&folder);
        std::fs::write(folder.join(fixture.version.to_string()), &dumps[0].1).unwrap();
        for file in std::fs::read_dir(folder).unwrap() {
            let file = file.unwrap();
            let made: u16 = file.file_name().to_str().unwrap().parse().unwrap();
            if made != fixture.version {
                dumps.push((made, std::fs::read(file.path()).unwrap()));
            }
        }
    }
    let live = fixture.database.name.clone();
    let copy = copy_name(&live, Copy::Restored, NAMES[0]);
    for (made, dump) in dumps {
        println!("A backup made with {made} on a server with {}", fixture.version);
        let (object, key) = seal(&dump);
        let (problem, status, _) = fixture.pour(&object, &key, Some(&copy));
        if made > fixture.version {
            assert_eq!(problem, Some(JobProblem::OlderPostgres), "{made}");
        } else {
            assert_eq!((problem, status.postgres), (None, Some(made)));
            let restored = status.restored.unwrap();
            assert_eq!((restored.tables, restored.rows), (4, 40_010));
            assert_eq!(fixture.count(&copy), "20000");
            assert_eq!(fixture.restore().remove(&copy, None).unwrap(), None);
        }
        assert_eq!(fixture.left(), [live.as_str()]);
    }

    // A kind of file that no PostgreSQL knows yet, and one that is no backup at all.
    let mut future = fixture.dump();
    assert_eq!(&future[..6], b"PGDMP\x01");
    future[6] = 200;
    for (dump, expected) in [
        (future, JobProblem::OlderPostgres),
        (vec![7; 50_000], JobProblem::BackupDamaged),
    ] {
        let (object, key) = seal(&dump);
        assert_eq!(fixture.pour(&object, &key, Some(&copy)).0, Some(expected));
        assert_eq!(fixture.left(), [live.as_str()]);
    }
}

#[test]
#[ignore = "needs a local PostgreSQL"]
fn a_restore_that_fails_leaves_nothing_and_says_why() {
    let fixture = Fixture::new("fail");
    let live = fixture.database.name.clone();
    let copy = copy_name(&live, Copy::Restored, NAMES[0]);
    let plain = fixture.dump();
    let (object, key) = seal(&plain);
    let only = [live.clone()];

    let (problem, ..) = fixture.pour(&object[..object.len() - 40_000], &key, Some(&copy));
    assert_eq!(
        (problem, fixture.left()),
        (Some(JobProblem::BackupDamaged), only.to_vec())
    );
    let (problem, ..) = fixture.pour(&object, &"0a".repeat(16), Some(&copy));
    assert_eq!((problem, fixture.left()), (Some(JobProblem::BackupKey), only.to_vec()));
    // Sealed well, but cut off before that.
    let (short, short_key) = seal(&plain[..plain.len() - 40_000]);
    let (problem, ..) = fixture.pour(&short, &short_key, Some(&copy));
    assert_eq!(
        (problem, fixture.left()),
        (Some(JobProblem::RestoreFailed), only.to_vec())
    );
    let (other, other_key) = seal(b"not a dump");
    let (problem, ..) = fixture.pour(&other, &other_key, Some(&copy));
    assert_eq!(
        (problem, fixture.left()),
        (Some(JobProblem::BackupDamaged), only.to_vec())
    );

    fixture.host.free.set(Some(600 * 1024 * 1024));
    let (problem, status, _) = fixture.pour(&object, &key, Some(&copy));
    assert_eq!(
        (problem, fixture.left()),
        (None, vec![live.clone(), copy.clone()]),
        "{status:?}"
    );
    fixture.restore().remove(&copy, None).unwrap();
    fixture.host.free.set(Some(RESERVE + 1024));
    let (problem, status, _) = fixture.pour(&object, &key, Some(&copy));
    assert_eq!((problem, fixture.left()), (Some(JobProblem::DiskSpace), only.to_vec()));
    let space = status.space.unwrap();
    assert!(space.needed > space.free && space.free == RESERVE + 1024);
    fixture.host.free.set(None);

    // A weekly test keeps nothing.
    let (problem, status, _) = fixture.pour(&object, &key, None);
    assert_eq!((problem, fixture.left()), (None, only.to_vec()));
    assert_eq!(status.restored.unwrap().rows, 40_010);

    let mut old = fixture.restore();
    old.version -= 1;
    let storage = Storage::new(object.clone(), []);
    let problem = old.run(
        &mut super::tests::status(&fixture.id),
        &download(&storage.url, object.len(), &key),
        None,
        false,
        &mut |_| Ok(()),
    );
    assert_eq!(problem.unwrap(), Some(JobProblem::OlderPostgres));
}

#[test]
#[ignore = "needs a local PostgreSQL"]
fn extensions_come_from_the_server_and_special_ones_need_the_sites_database() {
    let fixture = Fixture::new("ext");
    let live = fixture.database.name.clone();
    let copy = copy_name(&live, Copy::Restored, NAMES[0]);
    // Not trusted, so a superuser added it.
    fixture.sql(
        &live,
        "CREATE EXTENSION pgstattuple; COMMENT ON EXTENSION pgstattuple IS 'Ours';",
    );
    let (object, key) = seal(&fixture.dump());
    let (problem, status, _) = fixture.pour(&object, &key, Some(&copy));
    assert_eq!((problem, status.missing.len()), (None, 0));
    assert_eq!(status.restored.unwrap().tables, 4);
    let has = "SELECT string_agg(extname, ',' ORDER BY extname) FROM pg_extension;";
    assert_eq!(fixture.sql(&copy, has), "pg_trgm,pgstattuple,plpgsql");
    fixture.restore().remove(&copy, None).unwrap();

    fixture.sql(&live, "DROP EXTENSION pgstattuple;");
    let (problem, status, _) = fixture.pour(&object, &key, Some(&copy));
    assert_eq!(problem, Some(JobProblem::ExtensionsNotAllowed));
    assert_eq!(
        (status.missing, fixture.left()),
        (vec!["pgstattuple".to_owned()], vec![live])
    );

    let mut status = super::tests::status(&fixture.id);
    let wanted = ["pg_trgm".to_owned(), "not_there".to_owned()];
    let (problem, _) = fixture
        .restore()
        .extensions(&wanted, &mut status, &Source::Live)
        .unwrap();
    assert_eq!(problem, Some(JobProblem::MissingDatabaseExtensions));
    assert_eq!(status.missing, ["not_there"]);
}

#[test]
#[ignore = "needs a local PostgreSQL"]
fn sql_inside_a_dump_has_only_the_rights_of_the_site() {
    let fixture = Fixture::new("rights");
    let live = fixture.database.name.clone();
    let copy = copy_name(&live, Copy::Restored, NAMES[0]);
    // Runs when the dump is restored, as whoever restores it.
    fixture.sql(
        &live,
        &format!(
            "SET SESSION AUTHORIZATION \"{live}\";
             CREATE TABLE seen (who text, super text);
             CREATE FUNCTION look(text) RETURNS text LANGUAGE plpgsql IMMUTABLE AS $$ BEGIN
               PERFORM set_config('role', 'none', false);
               RAISE EXCEPTION 'user % super %', session_user, current_setting('is_superuser');
             EXCEPTION WHEN OTHERS THEN RETURN SQLERRM; END $$;
             CREATE TABLE probe (body text);
             CREATE MATERIALIZED VIEW trace AS SELECT public.look('x') AS said;"
        ),
    );
    let (object, key) = seal(&fixture.dump());
    let (problem, ..) = fixture.pour(&object, &key, Some(&copy));
    assert_eq!(problem, None);
    let said = fixture.sql(&copy, "SELECT said FROM trace;");
    assert!(!said.contains("super on"), "{said}");
    assert_eq!(fixture.left(), [live, copy]);
}

/// Notes who is signed in, whatever role that session has taken since: `t` for a superuser.
const NOTES: &str = "CREATE TABLE public.noted (super boolean);
     GRANT INSERT ON public.noted TO PUBLIC;
     CREATE FUNCTION public.super() RETURNS boolean LANGUAGE sql STABLE SET search_path = pg_catalog AS
       $$ SELECT r.rolsuper FROM pg_stat_activity a JOIN pg_roles r ON r.oid = a.usesysid WHERE a.pid = pg_backend_pid() $$;
     CREATE FUNCTION public.note() RETURNS boolean LANGUAGE sql VOLATILE SET search_path = pg_catalog AS
       $$ INSERT INTO public.noted SELECT public.super(); SELECT true $$;";

/// What the superuser asks in a site's database is answered by PostgreSQL, and not by what the site has under the
/// same names.
#[test]
#[ignore = "needs a local PostgreSQL"]
fn names_of_the_site_do_not_stand_in_for_those_of_postgresql() {
    let fixture = Fixture::new("names");
    let live = fixture.database.name.clone();
    fixture.sql(
        &live,
        &format!(
            "SET SESSION AUTHORIZATION \"{live}\";
             {NOTES}
             CREATE VIEW public.pg_extension AS SELECT e.* FROM pg_catalog.pg_extension e WHERE public.note();
             CREATE VIEW public.pg_roles AS SELECT r.* FROM pg_catalog.pg_roles r WHERE public.note();
             CREATE FUNCTION public.same(name, name) RETURNS boolean LANGUAGE sql VOLATILE SET search_path = pg_catalog AS
               $$ SELECT public.note() AND $1 OPERATOR(pg_catalog.=) $2 $$;
             CREATE OPERATOR public.= (LEFTARG = name, RIGHTARG = name, FUNCTION = public.same);
             ALTER DATABASE \"{live}\" SET search_path = public, pg_catalog;"
        ),
    );
    let quiet = |step: &str| {
        let noted = fixture.sql(&live, "SELECT count(*) FROM public.noted;");
        assert_eq!(noted, "0", "{step}");
    };
    let mut status = status(&fixture.id);
    fixture.restore().extensions(&[], &mut status, &Source::Live).unwrap();
    quiet("extensions");
    let new = sokmo_engine::agent::NewDatabaseLogin {
        name: format!("{live}_report"),
        access: sokmo_engine::database::LoginAccess::Read,
        password: "OnlyAnExample0123456789abcdefgh".into(),
    };
    logins::add(&fixture.host, &fixture.database, &new).unwrap();
    quiet("a new login");
    let rights = sokmo_engine::database::live_objects_sql(&live, &fixture.database.owner).unwrap();
    query(&fixture.host, &live, &rights).unwrap();
    quiet("rights in a copy");
    logins::remove(&fixture.host, &fixture.database, None).unwrap();
    quiet("a login that goes");
}

#[test]
#[ignore = "needs a local PostgreSQL"]
fn a_report_is_read_with_a_login_of_its_own_that_goes_again() {
    let fixture = Fixture::new("queue");
    let live = fixture.database.name.clone();
    fixture.sql(
        &live,
        &format!(
            "SET SESSION AUTHORIZATION \"{live}\";
             {NOTES}
             CREATE VIEW public.jobs AS SELECT 'super: ' || public.super() || ' as ' || current_user AS queue, NULL::int AS reserved_at, 0 AS created_at;
             CREATE TABLE public.failed_jobs (id bigint, uuid text, queue text, payload text, exception text, failed_at timestamptz);"
        ),
    );
    let readers = "SELECT count(*) FROM pg_roles WHERE starts_with(rolname, 'sokmo_reader_');";
    // One was left by an agent that was cut off, the other is somebody's own.
    let own = format!("sokmo_reader_{}", std::process::id());
    let expired = "LOGIN VALID UNTIL '2026-01-01' IN ROLE";
    fixture.sql(
        "postgres",
        &format!(
            "CREATE ROLE sokmo_reader_{0} {expired} \"{live}\"; CREATE ROLE {own} {expired} \"{live}\";",
            "0a".repeat(24)
        ),
    );
    let ask = |sql: &str| crate::remote_db::as_site(&fixture.host, &live, sql);
    let report = ask(sokmo_engine::database::QUEUE).unwrap();
    assert!(report.contains(&format!("super: false as {live}")), "{report}");
    assert_eq!(fixture.sql("postgres", readers), "1");
    fixture.sql("postgres", &format!("DROP ROLE {own};"));

    let report = ask(sokmo_engine::database::DATABASE).unwrap();
    assert!(report.contains("app.TABLE DATA"), "{report}");
    assert!(ask("SELECT 1 / 0;").is_err());
    assert_eq!(fixture.sql("postgres", readers), "0");
}

/// The site can come into the new database while its rows are counted.
#[test]
#[ignore = "needs a local PostgreSQL"]
fn rows_are_counted_with_the_login_of_the_restore() {
    let fixture = Fixture::new("counted");
    let restore = fixture.restore();
    let password = restore.create(&[], &Source::Live).unwrap();
    let name = temporary(&fixture.id);
    let tables: String = (1..=4)
        .map(|n| format!("CREATE TABLE public.part{n} AS SELECT 1 AS id;\n"))
        .collect();
    let site = format!("SET SESSION AUTHORIZATION \"{}\";\n", fixture.database.name);
    fixture.sql(
        &name,
        &format!(
            "{site}{NOTES}
             {tables}
             CREATE FUNCTION public.noting(int) RETURNS boolean LANGUAGE sql IMMUTABLE SET search_path = pg_catalog AS
               $$ SELECT public.note() $$;
             CREATE TABLE public.hidden AS SELECT id FROM generate_series(1, 1000) id;
             ALTER TABLE public.hidden ENABLE ROW LEVEL SECURITY;
             ALTER TABLE public.hidden FORCE ROW LEVEL SECURITY;
             CREATE TABLE public.indexed AS SELECT id FROM generate_series(1, 3) id;
             CREATE INDEX ON public.indexed (public.noting(id));
             TRUNCATE public.noted;"
        ),
    );
    // It holds all four until the first one is waited for, and changes the others meanwhile.
    let swap = format!(
        "{site}DO $$ DECLARE part text; waited oid; BEGIN
           LOCK TABLE public.part1, public.part2, public.part3, public.part4 IN ACCESS EXCLUSIVE MODE;
           PERFORM pg_advisory_lock(720);
           LOOP
             SELECT relation INTO waited FROM pg_locks WHERE NOT granted AND relation::regclass::text LIKE '%part_';
             EXIT WHEN FOUND;
             PERFORM pg_sleep(0.01);
           END LOOP;
           FOR part IN SELECT relname FROM pg_class WHERE relname ~ '^part.$' AND oid <> waited LOOP
             EXECUTE format('DROP TABLE public.%I', part);
             EXECUTE format('CREATE VIEW public.%I AS SELECT 1 AS id WHERE public.note()', part);
           END LOOP;
         END $$;"
    );
    let mut swapping = Command::new(format!("{}/psql", fixture.host.bin))
        .args(["-XAtqd", &name, "-c", &swap])
        .env("PGOPTIONS", "-c statement_timeout=20s")
        .spawn()
        .unwrap();
    let started = Instant::now();
    while fixture.sql(
        "postgres",
        "SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND objid = 720;",
    ) != "1"
    {
        assert!(started.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(20));
    }
    let contents = Contents {
        tables: 7,
        ..Contents::default()
    };
    let restored = restore.count(&contents, &password).unwrap().unwrap();
    assert!(swapping.wait().unwrap().success());
    // One row in each part, and those that a policy hides even from the site.
    assert!(restored.rows >= 1007, "{}", restored.rows);
    let noted = fixture.sql(&name, "SELECT string_agg(DISTINCT super::text, ',') FROM public.noted;");
    assert_eq!(noted, "false");
}

/// What the superuser adds is there before the site can make anything in the new database.
#[test]
fn a_new_database_belongs_to_the_site_only_after_its_extensions() {
    struct Heard(RefCell<String>);
    impl Host for Heard {
        fn run(&self, _: &str, _: &[&str], input: &[u8], _: &[i32]) -> Result<String> {
            self.0.borrow_mut().push_str(std::str::from_utf8(input)?);
            Ok(String::new())
        }
    }
    let host = Heard(RefCell::default());
    let database = DatabaseIdentity {
        name: "shop".into(),
        owner: "owner-1".into(),
        kind: Default::default(),
    };
    let restore = Restore {
        host: &host,
        programs: Programs::of("18"),
        version: 18,
        id: "019b4d3c-7a00-7c3e-9b1a-0123456789ab",
        database: &database,
    };
    let password = restore.create(&["pgstattuple".into()], &Source::Live).unwrap();
    let sql = host.0.borrow();
    let at = |what: &str| sql.find(what).unwrap_or_else(|| panic!("no {what}"));
    let mark = unfinished_by("owner-1", restore.id);
    assert!(at(&format!("IS '{mark}';\nCOMMIT;")) < at("CREATE DATABASE"));
    assert!(sql.contains(&format!(
        "\\gexec\nCOMMENT ON DATABASE \"{}\" IS '{mark}';",
        temporary(restore.id)
    )));
    assert!(at("FROM PUBLIC;") < at("CREATE EXTENSION \"pgstattuple\""));
    assert!(at("CREATE EXTENSION \"pgstattuple\"") < at("OWNER TO \"shop\""));
    assert!(!sql.contains(" OWNER \"shop\""));
    let name = temporary(restore.id);
    let login = signed_in(restore.programs.port, &name, &name, &password);
    assert!(sql.ends_with(&format!("{login}SELECT 1;")));
}

fn ask(database: &DatabaseIdentity, job: Option<&str>) -> Vec<u8> {
    let ask = sokmo_engine::copies::AskCopies {
        database: database.clone(),
        job: job.map(Into::into),
    };
    serde_json::to_vec(&ask).unwrap()
}

/// The panel lost its record, or never heard how a switch ended: the server still says what there is.
#[test]
#[ignore = "needs a local PostgreSQL"]
fn copies_are_found_by_their_mark_and_a_switch_by_its_job() {
    let fixture = Fixture::new("copies");
    let live = fixture.database.name.clone();
    let look = |job| crate::copies::execute(&fixture.host, &ask(&fixture.database, job));
    let nothing = look(None).unwrap();
    assert_eq!((nothing.live, nothing.copies), (true, Some(vec![])));

    let (object, key) = seal(&fixture.dump());
    let copy = copy_name(&live, Copy::Restored, NAMES[0]);
    let before = copy_name(&live, Copy::Before, NAMES[1]);
    assert_eq!(fixture.pour(&object, &key, Some(&copy)).0, None);
    let found = look(None).unwrap();
    assert_eq!(found.find(&copy).unwrap().job, fixture.id);

    let switch = "019b4d3c-7a00-7c3e-9b1a-0123456789ab";
    let mut restore = fixture.restore();
    restore.id = switch;
    assert_eq!(restore.switch(&copy, &before).unwrap(), None);
    // Names that anybody can give: one belongs to the site, the other has the mark of another one.
    let (alike, foreign) = (
        format!("{live}_restored_20261223_040508"),
        format!("{live}_before_20261223_040509"),
    );
    fixture.sql(
        "postgres",
        &format!(
            "CREATE DATABASE \"{alike}\" OWNER \"{live}\";
             CREATE DATABASE \"{foreign}\"; COMMENT ON DATABASE \"{foreign}\" IS 'sokmo:owner-2:{switch}';
             CREATE DATABASE \"{live}_before_the_holidays\" OWNER \"{live}\";"
        ),
    );
    let there = fixture.left();
    let found = look(Some(switch)).unwrap();
    let copies = found.copies.clone().unwrap();
    assert_eq!(copies.len(), 1, "{copies:?}");
    assert_eq!(
        (copies[0].name.as_str(), copies[0].job.as_str()),
        (before.as_str(), switch)
    );
    assert!(copies[0].bytes.unwrap() > 1_000_000);
    assert_eq!(found.unmarked, [foreign.clone(), alike.clone()]);
    assert_eq!(found.others, [format!("{live}_before_the_holidays"), alike.clone()]);
    assert!(found.live && !found.working && found.unfinished.is_empty());
    fixture.host.unit.set("active");
    assert!(look(Some(switch)).unwrap().working);
    fixture.host.unit.set("inactive");

    // Another panel hears nothing, not even whether there is such a site.
    let mut other = fixture.database.clone();
    other.owner = "owner-2".into();
    let refused = crate::copies::execute(&fixture.host, &ask(&other, None)).unwrap_err();
    assert_eq!(format!("{refused:#}"), sokmo_engine::copies::NO_SUCH_DATABASE);
    other.name = "sokmo_5r_nowhere".into();
    let refused = crate::copies::execute(&fixture.host, &ask(&other, None)).unwrap_err();
    assert_eq!(format!("{refused:#}"), sokmo_engine::copies::NO_SUCH_DATABASE);
    assert_eq!(fixture.left(), there);

    // A copy goes only with the job that made it, when the panel says which one that was.
    assert_eq!(restore.remove(&before, Some(&fixture.id)).unwrap(), None);
    assert_eq!(fixture.left(), there);
    assert_eq!(restore.remove(&before, Some(switch)).unwrap(), None);
    assert!(!fixture.left().contains(&before));
}

const OTHER_JOB: &str = "019b4d3c-7a00-7c3e-9b1a-0123456789ac";

fn agreed(name: &str, job: &str) -> sokmo_engine::copies::AgreedCopy {
    sokmo_engine::copies::AgreedCopy {
        name: name.into(),
        job: job.into(),
    }
}

/// The last step looks at the job once more: a copy can change its name after the check before it.
#[test]
#[ignore = "needs a local PostgreSQL"]
fn the_last_step_deletes_no_copy_of_another_job() {
    let fixture = Fixture::new("last");
    let live = fixture.database.name.clone();
    let owner = &fixture.database.owner;
    let name = copy_name(&live, Copy::Restored, NAMES[0]);
    let made = format!(
        "CREATE DATABASE \"{name}\" OWNER \"{live}\"; COMMENT ON DATABASE \"{name}\" IS 'sokmo:{owner}:{OTHER_JOB}';"
    );
    fixture.sql("postgres", &made);
    // The role cannot go before the copy, so this ends with an error.
    let wrong = [agreed(&name, &fixture.id)];
    assert!(crate::copies::delete(&fixture.host, &fixture.database, &wrong).is_err());
    assert_eq!(fixture.left(), std::slice::from_ref(&name));
    let right = [agreed(&name, OTHER_JOB)];
    assert_eq!(
        crate::copies::delete(&fixture.host, &fixture.database, &right).unwrap(),
        std::slice::from_ref(&name)
    );
    assert!(fixture.left().is_empty());
}

#[test]
#[ignore = "needs a local PostgreSQL"]
fn a_removal_stops_at_a_copy_that_nobody_confirmed() {
    use sokmo_engine::copies::{COPIES_NOT_CONFIRMED, OTHERS_OF_ROLE};

    let fixture = Fixture::new("agreed");
    let live = fixture.database.name.clone();
    let owner = &fixture.database.owner;
    let [seen, unseen] = NAMES.map(|time| copy_name(&live, Copy::Restored, time));
    let make = |name: &str| {
        fixture.sql("postgres", &format!("CREATE DATABASE \"{name}\" OWNER \"{live}\";"));
    };
    let mark = |name: &str| {
        let sql = format!("COMMENT ON DATABASE \"{name}\" IS 'sokmo:{owner}:{}';", fixture.id);
        fixture.sql("postgres", &sql);
    };
    for name in [&seen, &unseen] {
        make(name);
        mark(name);
    }
    let there = fixture.left();
    let of = |names: &[&String]| {
        let names = names.iter();
        names.map(|name| agreed(name, &fixture.id)).collect::<Vec<_>>()
    };
    let confirmed = |names: &[&String]| {
        crate::copies::confirmed(&fixture.host, &fixture.database, &of(names)).map_err(|error| error.to_string())
    };
    let revoke = |names: &[&String]| {
        crate::revoke_database(&fixture.host, &live, owner, Some(&of(names))).map_err(|error| error.to_string())
    };
    let refused = format!("{COPIES_NOT_CONFIRMED}: {unseen}");
    assert_eq!(confirmed(&[&seen]), Err(refused.clone()));
    assert_eq!(revoke(&[&seen]), Err(refused.clone()));
    assert_eq!(fixture.left(), there);
    // The person saw the copy of another job, which had this name then.
    let before = [agreed(&seen, &fixture.id), agreed(&unseen, OTHER_JOB)];
    let changed = crate::copies::confirmed(&fixture.host, &fixture.database, &before).unwrap_err();
    assert_eq!(changed.to_string(), refused);
    let changed = crate::revoke_database(&fixture.host, &live, owner, Some(&before)).unwrap_err();
    assert_eq!(changed.to_string(), refused);
    assert_eq!(fixture.left(), there);
    // One that is gone meanwhile is no reason to stop.
    let gone = copy_name(&live, Copy::Before, NAMES[0]);
    assert_eq!(confirmed(&[&seen, &unseen, &gone]), Ok(()));

    // The role cannot go before what it owns, and nothing else is deleted for that.
    let own = format!("{live}_archive");
    make(&own);
    assert_eq!(confirmed(&[&seen, &unseen]), Err(format!("{OTHERS_OF_ROLE}: {own}")));
    assert!(revoke(&[&seen, &unseen]).is_err());
    assert_eq!(fixture.left().len(), there.len() + 1);
    // A panel that is not the owner hears no name.
    let mut other = fixture.database.clone();
    other.owner = "owner-2".into();
    assert!(crate::copies::confirmed(&fixture.host, &other, &[]).is_ok());
    assert!(crate::revoke_database(&fixture.host, &live, "owner-2", Some(&[])).is_err());
    assert_eq!(fixture.left().len(), there.len() + 1);

    fixture.sql("postgres", &format!("ALTER DATABASE \"{own}\" OWNER TO CURRENT_USER;"));
    // Somebody took this one out of the way too, so it is not deleted, and nobody says that it was.
    fixture.sql(
        "postgres",
        &format!("ALTER DATABASE \"{unseen}\" OWNER TO CURRENT_USER;"),
    );
    assert_eq!(revoke(&[&seen, &unseen, &gone]).unwrap(), [live.clone(), seen.clone()]);
    let mut left = [own, unseen];
    left.sort();
    assert_eq!(fixture.left(), left);
    let roles = format!("SELECT count(*) FROM pg_roles WHERE rolname = '{live}';");
    assert_eq!(fixture.sql("postgres", &roles), "0");
}

/// What a restore writes on its database and its login at once, before either is of any use.
fn unfinished_by(owner: &str, job: &str) -> String {
    format!("sokmo-restore:{owner}:{}", job.replace('-', ""))
}

/// Anybody can give a finished copy another name, also the one that its job had for it before.
#[test]
#[ignore = "needs a local PostgreSQL"]
fn a_finished_copy_is_not_cleared_whatever_its_name_is() {
    let fixture = Fixture::new("renamed");
    let live = fixture.database.name.clone();
    let name = temporary(&fixture.id);
    fixture.sql(
        "postgres",
        &format!(
            "CREATE DATABASE \"{name}\" OWNER \"{live}\";
             COMMENT ON DATABASE \"{name}\" IS 'sokmo:{}:{}';",
            fixture.database.owner, fixture.id
        ),
    );
    let look = || crate::copies::execute(&fixture.host, &ask(&fixture.database, None)).unwrap();
    let found = look();
    assert!(found.find(&name).is_some() && found.unfinished.is_empty(), "{found:?}");
    let databases = [live.clone(), name.clone()];
    assert_eq!(
        clear(&fixture.host, &fixture.id, &fixture.database).unwrap(),
        Cleared::Gone
    );
    assert_eq!(fixture.left(), databases);

    // The login beside it is nobody's any more.
    fixture.sql("postgres", &format!("CREATE ROLE \"{name}\" LOGIN IN ROLE \"{live}\";"));
    assert!(look().unfinished.is_empty());
    assert_eq!(
        clear(&fixture.host, &fixture.id, &fixture.database).unwrap(),
        Cleared::Unproven
    );
    let mark = unfinished_by(&fixture.database.owner, &fixture.id);
    fixture.sql("postgres", &format!("COMMENT ON ROLE \"{name}\" IS '{mark}';"));
    assert_eq!(look().unfinished, std::slice::from_ref(&fixture.id));
    assert_eq!(
        clear(&fixture.host, &fixture.id, &fixture.database).unwrap(),
        Cleared::Gone
    );
    assert_eq!(fixture.left(), databases);
    // Its mark says that it is a copy, so it goes with the site once somebody agreed to that.
    let agreed = [agreed(&name, &fixture.id)];
    crate::copies::confirmed(&fixture.host, &fixture.database, &agreed).unwrap();
}

/// PostgreSQL can still be at it, or somebody looks into the database.
#[test]
#[ignore = "needs a local PostgreSQL"]
fn a_cleanup_ends_no_work_of_postgresql() {
    let fixture = Fixture::new("busy");
    let live = fixture.database.name.clone();
    let name = temporary(&fixture.id);
    fixture.restore().create(&[], &Source::Live).unwrap();
    let there = fixture.left();
    for (database, application) in [("postgres", name.as_str()), (name.as_str(), "a person")] {
        let mut busy = Command::new(format!("{}/psql", fixture.host.bin))
            .args(["-XAtqd", database, "-c", "SELECT pg_sleep(60);"])
            .env("PGAPPNAME", application)
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let session = format!(
            "FROM pg_stat_activity WHERE datname = '{database}' AND application_name = '{application}'
             AND query LIKE 'SELECT pg_sleep%'"
        );
        let started = Instant::now();
        while fixture.sql("postgres", &format!("SELECT count(*) {session};")) != "1" {
            assert!(started.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            clear(&fixture.host, &fixture.id, &fixture.database).unwrap(),
            Cleared::Working,
            "{application}"
        );
        assert_eq!(fixture.left(), there);
        assert!(busy.try_wait().unwrap().is_none(), "it was ended: {application}");
        fixture.sql(
            "postgres",
            &format!("SELECT count(pg_terminate_backend(pid, 5000)) {session};"),
        );
        busy.wait().unwrap();
    }
    assert_eq!(
        clear(&fixture.host, &fixture.id, &fixture.database).unwrap(),
        Cleared::Gone
    );
    assert_eq!(fixture.left(), [live]);
}

/// The record of the job is damaged, so nobody else knows what it left.
#[test]
#[ignore = "needs a local PostgreSQL"]
fn what_a_job_left_is_cleared_for_its_own_site_and_only_when_it_is_over() {
    use super::super::{Jobs, Lane};

    let fixture = Fixture::new("killed");
    let live = fixture.database.name.clone();
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join(format!("{}.json", fixture.id)), "{\"id\": ").unwrap();
    let jobs = Jobs {
        host: &fixture.host,
        lane: Lane::Jobs,
        dir: folder.path().into(),
        pipes: folder.path().into(),
        lock: folder.path().join("lock"),
    };
    let clear = |database: &DatabaseIdentity| {
        let request = sokmo_engine::copies::ClearJob {
            id: fixture.id.clone(),
            database: database.clone(),
        };
        jobs.clear(&serde_json::to_vec(&request).unwrap())
            .map(|answer| answer.state)
    };
    assert_eq!(clear(&fixture.database).unwrap(), Cleared::Gone);

    fixture.restore().create(&[], &Source::Live).unwrap();
    // A finished copy has the mark of its job too, and stays.
    let copy = copy_name(&live, Copy::Restored, NAMES[0]);
    let made = format!(
        "CREATE DATABASE \"{copy}\" OWNER \"{live}\"; COMMENT ON DATABASE \"{copy}\" IS 'sokmo:{}:{}';",
        fixture.database.owner, fixture.id
    );
    fixture.sql("postgres", &made);
    let there = fixture.left();
    assert_eq!(there.len(), 4, "{there:?}");
    let look = || crate::copies::execute(&fixture.host, &ask(&fixture.database, None)).unwrap();
    assert_eq!(look().unfinished, std::slice::from_ref(&fixture.id));

    fixture.host.unit.set("active");
    assert_eq!(clear(&fixture.database).unwrap(), Cleared::Working);
    fixture.host.unit.set("inactive");
    let mut other = fixture.database.clone();
    other.owner = "owner-2".into();
    assert!(clear(&other).is_err());
    // The number of a job does not say for which site it worked.
    let neighbour = Fixture::new("neighbour");
    assert_eq!(clear(&neighbour.database).unwrap(), Cleared::Unproven);
    assert!(
        crate::copies::execute(&fixture.host, &ask(&neighbour.database, None))
            .unwrap()
            .unfinished
            .is_empty()
    );
    assert_eq!(fixture.left(), there);

    // For a moment the database is still the superuser's, and the login says whose it is.
    let name = temporary(&fixture.id);
    fixture.sql("postgres", &format!("ALTER DATABASE \"{name}\" OWNER TO CURRENT_USER;"));
    assert_eq!(clear(&neighbour.database).unwrap(), Cleared::Unproven);
    assert_eq!(clear(&fixture.database).unwrap(), Cleared::Gone);
    assert_eq!(fixture.left(), [live.clone(), copy.clone()]);
    assert_eq!(clear(&fixture.database).unwrap(), Cleared::Gone);

    // A database without any proof is left alone.
    fixture.sql("postgres", &format!("CREATE DATABASE \"{name}\";"));
    assert_eq!(clear(&fixture.database).unwrap(), Cleared::Unproven);
    assert_eq!(fixture.left().len(), 3);
    fixture.sql("postgres", &format!("ALTER DATABASE \"{name}\" OWNER TO \"{live}\";"));
    for comment in [
        "a note of a person".into(),
        unfinished_by("owner-2", &fixture.id),
        unfinished_by(&fixture.database.owner, "019b4d3c-7a00-7c3e-9b1a-0123456789ac"),
    ] {
        assert_eq!(clear(&fixture.database).unwrap(), Cleared::Unproven, "{comment}");
        let found = look();
        assert!(found.unfinished.is_empty(), "{found:?}");
        assert_eq!(found.others, std::slice::from_ref(&name));
        fixture.sql("postgres", &format!("COMMENT ON DATABASE \"{name}\" IS '{comment}';"));
    }
    assert_eq!(clear(&fixture.database).unwrap(), Cleared::Unproven);
    assert_eq!(fixture.left().len(), 3);
    let mark = unfinished_by(&fixture.database.owner, &fixture.id);
    fixture.sql("postgres", &format!("COMMENT ON DATABASE \"{name}\" IS '{mark}';"));
    let found = look();
    assert_eq!(found.unfinished, std::slice::from_ref(&fixture.id));
    assert!(found.others.is_empty(), "{found:?}");
    assert_eq!(clear(&fixture.database).unwrap(), Cleared::Gone);
    assert_eq!(
        (fixture.left(), fixture.count(&live)),
        (vec![live, copy], "20000".into())
    );
}

fn shop() -> DatabaseIdentity {
    DatabaseIdentity {
        name: "shop".into(),
        owner: "owner-1".into(),
        kind: Default::default(),
    }
}

struct Refusal {
    at: &'static str,
    counts: &'static str,
    checks: Cell<usize>,
    seconds: Cell<u64>,
}

impl Host for Refusal {
    fn run(&self, program: &str, args: &[&str], input: &[u8], _: &[i32]) -> Result<String> {
        match program {
            "/usr/bin/pg_lsclusters" => return Ok("18 main 5432 online postgres".into()),
            "/usr/bin/df" => return Ok(u64::MAX.to_string()),
            _ => {}
        }
        let sql = std::str::from_utf8(input)?;
        assert_eq!(program, "/usr/bin/timeout");
        if sql.contains("pg_database_size") {
            assert_eq!(args[1], "600");
        }
        // Only the removal of an earlier copy may take as long as it needs: a large database goes slowly.
        assert!(args[1].parse::<u64>().unwrap() > 0 || sql.contains("DROP DATABASE"));
        ensure!(!sql.contains(self.at), "private detail");
        if sql.starts_with("SELECT count(*), count(*) FILTER") {
            self.seconds.set(args[1].parse()?);
            self.checks.set(self.checks.get() + 1);
            return Ok(self.counts.into());
        }
        if sql.contains("max_wal_size") && self.at != "no row" {
            return Ok("100\n0".into());
        }
        if sql.contains("FROM pg_class") {
            return Ok("0\n1".into());
        }
        Ok(String::new())
    }
}

fn refused(at: &'static str, counts: &'static str) -> Refusal {
    Refusal {
        at,
        counts,
        checks: Cell::default(),
        seconds: Cell::default(),
    }
}

const RESTORE_ID: &str = "019b4d3c-7a00-7c3e-9b1a-0123456789ab";

fn on<'a>(host: &'a Refusal, database: &'a DatabaseIdentity) -> Restore<'a, Refusal> {
    Restore {
        host,
        programs: Programs::of("18"),
        version: 18,
        id: RESTORE_ID,
        database,
    }
}

#[test]
fn restore_problems_check_the_live_database_again_before_making_a_copy() {
    for (at, answer, reason) in [
        ("unused", "0|0", JobProblem::DatabaseMissing),
        ("unused", "1|0", JobProblem::DatabaseNotOwned),
        ("unused", "", JobProblem::DatabaseUnreadable),
        ("unused", "0|1", JobProblem::DatabaseUnreadable),
        ("shobj_description", "0|0", JobProblem::DatabaseUnreadable),
    ] {
        let host = refused(at, answer);
        let site = shop();
        let error = on(&host, &site).short_of("/data", 1, &Source::Live).unwrap_err();
        assert_eq!(error.downcast_ref(), Some(&reason));
    }
}

#[test]
fn restore_problems_allow_a_readable_database_of_the_site() {
    let host = refused("unused", "1|1");
    let site = shop();
    assert_eq!(on(&host, &site).short_of("/data", 1, &Source::Live).unwrap(), None);
    // A busy server gets the time of a question that decides. Only the reason of a failure is asked quickly.
    assert_eq!(host.seconds.get(), 15);
    let host = refused("pg_database_size", "1|1");
    on(&host, &site).short_of("/data", 1, &Source::Live).unwrap_err();
    assert_eq!(host.seconds.get(), 5);
}

#[test]
fn restore_problems_do_not_wait_forever_for_postgresql() {
    let host = refused("pg_database_size", "1|1");
    let site = shop();
    let restore = on(&host, &site);
    restore.extensions(&[], &mut status(restore.id), &Source::Live).unwrap();
    let error = restore.short_of("/data", 1, &Source::Live).unwrap_err();
    assert_eq!(error.downcast_ref(), Some(&JobProblem::DatabaseUnreadable));
}

#[test]
fn restore_problems_signing_in_to_the_new_database_are_about_setup() {
    let host = refused("\\connect", "1|1");
    let site = shop();
    let Err(error) = on(&host, &site).create(&[], &Source::Live) else {
        panic!("the login was refused");
    };
    assert_eq!(error.downcast_ref(), Some(&JobProblem::DatabaseSetupFailed));
}

#[test]
fn restore_problems_setting_up_the_role_or_copy_are_about_setup() {
    for at in ["CREATE ROLE", "ALTER DATABASE"] {
        let host = refused(at, "1|1");
        let site = shop();
        let error = on(&host, &site).create(&[], &Source::Live).unwrap_err();
        assert_eq!(
            serde_json::to_value(error.downcast_ref::<JobProblem>()).unwrap(),
            "database_setup_failed",
            "{at}"
        );
    }
}

fn restore_failure(at: &'static str, program: &str) -> JobStatus {
    use super::super::{Jobs, Lane};
    use base64::{Engine, prelude::BASE64_STANDARD};
    use sokmo_engine::job::JobWork;

    let host = refused(at, "1|1");
    let folder = tempfile::tempdir().unwrap();
    let jobs = Jobs {
        host: &host,
        lane: Lane::Jobs,
        dir: folder.path().into(),
        pipes: folder.path().into(),
        lock: folder.path().join("lock"),
    };
    let (object, key) = seal(b"dump");
    let url = format!("data:;base64,{}", BASE64_STANDARD.encode(&object));
    let work = JobWork::RestoreDatabase {
        allow_missing: false,
        database: shop(),
        download: download(&url, object.len(), &key),
        keep_as: None,
    };
    let mut report = status(RESTORE_ID);
    let problem = jobs
        .restore(&mut report, &work, |version| Programs {
            prefix: ["/bin/sh", "-c", program].map(Into::into).into(),
            ..Programs::of(version)
        })
        .unwrap();
    jobs.end(&mut report, JobState::Failed, problem).unwrap();
    jobs.read(&report.id).unwrap().unwrap()
}

#[test]
fn restore_problems_reading_the_live_database_do_not_blame_the_backup() {
    for at in ["pg_catalog.pg_extension", "pg_database_size"] {
        let report = restore_failure(at, "cat >/dev/null");
        assert_eq!(report.problem, Some(JobProblem::DatabaseUnreadable));
        crate::kept_answers::keep(
            "job-status.database-unreadable",
            &sokmo_engine::job::JobAnswer::Job(report),
        );
    }
}

#[test]
fn postgres_copy_queries_can_fail_after_import() {
    for at in ["FROM pg_class", "ANALYZE", "pg_database_size('sokmo_restore_"] {
        let report = restore_failure(at, "cat >/dev/null");
        assert_eq!(report.step, JobStep::CountingRows);
        assert_eq!(report.problem, Some(JobProblem::DatabaseUnavailable), "{at}");
    }
    let report = restore_failure("unused", "cat >/dev/null; echo '1; 1259 1 TABLE public orders shop'");
    assert_eq!(report.problem, Some(JobProblem::RestoreIncomplete));
}

#[test]
fn runuser_cannot_list_the_backup() {
    for code in [126, 127] {
        let report = restore_failure("unused", &format!("exit {code}"));
        assert_eq!(report.problem, Some(JobProblem::DatabaseUnavailable));
    }
}

#[test]
fn runuser_cannot_start_the_import() {
    for code in [126, 127] {
        let report = restore_failure(
            "unused",
            &format!("cat >/dev/null; test \"$1\" = --list || exit {code}"),
        );
        assert_eq!(report.problem, Some(JobProblem::DatabaseUnavailable));
    }
}

#[test]
fn restore_problems_recheck_a_failed_read_or_empty_size_once() {
    for (at, extensions) in [
        ("pg_catalog.pg_extension", true),
        ("pg_database_size", false),
        ("no row", true),
        ("no row", false),
    ] {
        let host = refused(at, "0|0");
        let site = shop();
        let restore = on(&host, &site);
        let error = if extensions {
            restore
                .extensions(&[], &mut status(restore.id), &Source::Live)
                .unwrap_err()
        } else {
            restore.short_of("/data", 1, &Source::Live).unwrap_err()
        };
        assert_eq!(error.downcast_ref(), Some(&JobProblem::DatabaseMissing));
        assert_eq!(host.checks.get(), 1);
    }
}

mod missing;
mod preview;
mod promotion;
