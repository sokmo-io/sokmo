use super::*;

fn shell(script: &str) -> Result<(u64, Option<JobProblem>)> {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", script]);
    let mut total = 0;
    let problem = dump(command, &mut io::sink(), |bytes| {
        total = bytes;
        Ok(())
    })?;
    Ok((total, problem))
}

#[test]
fn a_dump_is_counted_and_its_end_is_judged() {
    let count = |script| shell(script).unwrap();
    assert_eq!(count("head -c 3000000 /dev/zero"), (3_000_000, None));
    // More than a pipe holds on both sides at once.
    let both = "head -c 300000 /dev/zero >&2; head -c 300000 /dev/zero; head -c 300000 /dev/zero >&2";
    assert_eq!(count(both), (300_000, None));
    assert_eq!(count("exit 0"), (0, Some(JobProblem::DumpFailed)));
    assert_eq!(count("echo x; exit 1"), (2, Some(JobProblem::DumpFailed)));
    let locked = "echo 'pg_dump: detail: Query was: LOCK TABLE public.t IN ACCESS SHARE MODE' >&2; exit 1";
    assert_eq!(count(locked), (0, Some(JobProblem::TableLocked)));
    // Stopped from outside: systemd knows why, so the runner must not decide.
    for stopped in [
        "kill -9 $$",
        "exit 143",
        "echo 'pg_dump: terminated by user' >&2; exit 1",
    ] {
        assert!(shell(stopped).is_err(), "{stopped}");
    }
}

#[expect(deprecated)]
pub(super) fn new_key() -> age::x25519::Identity {
    age::x25519::Identity::generate()
}

fn back_up(
    storage: &Storage,
    key: &age::x25519::Identity,
    script: &str,
) -> (JobStatus, Result<Option<JobProblem>>, String) {
    back_up_with(DatabaseKind::Postgresql, storage, key, script)
}

fn back_up_with(
    program: DatabaseKind,
    storage: &Storage,
    key: &age::x25519::Identity,
    script: &str,
) -> (JobStatus, Result<Option<JobProblem>>, String) {
    let fixture = Fixture::new();
    let id = id(NEW, 1);
    let mut status = job(fixture.start(&id).unwrap());
    status.database = program;
    let recipient = key.to_public().to_string();
    let mut command = Command::new("/bin/sh");
    command.args(["-c", script]);
    let result = fixture
        .jobs()
        .back_up(&mut status, command, &storage.upload(&recipient, 3));
    (status, result, fixture.kept())
}

#[test]
fn storage_gets_the_dump_encrypted_and_only_the_key_opens_it() {
    let key = new_key();
    let storage = Storage::new([]);
    // Longer than one part, and with text that is easy to find when it is not encrypted.
    let (status, result, _) = back_up(&storage, &key, "yes planted-row | head -c 6000000");
    assert_eq!(result.unwrap(), None);
    let object = storage.object();
    assert_eq!(status.bytes, object.len() as u64);
    assert!(object.starts_with(b"age-encryption.org/v1\n"));
    assert!(!object.windows(11).any(|text| text == b"planted-row"));

    let open = |key: &age::x25519::Identity, object: &[u8]| -> Result<Vec<u8>> {
        let mut data = Vec::new();
        age::Decryptor::new(object)?
            .decrypt(std::iter::once(key as _))?
            .read_to_end(&mut data)?;
        Ok(data)
    };
    let data = open(&key, &object).unwrap();
    assert_eq!(data.len(), 6_000_000);
    assert!(data.starts_with(b"planted-row\nplanted-row\n"));
    assert!(open(&key, &object[..object.len() / 2]).is_err(), "cut off");
    assert!(open(&new_key(), &object).is_err(), "wrong key");
}

#[test]
fn a_backup_that_fails_says_why_and_never_sends_its_end() {
    let key = new_key();
    let storage = Storage::new([]);
    let (_, result, _) = back_up(&storage, &key, "head -c 100000 /dev/zero; exit 1");
    assert_eq!(result.unwrap(), Some(JobProblem::DumpFailed));
    assert!(storage.object().is_empty());

    let storage = Storage::new([Act::Accept, Act::Answer(403)]);
    let (status, result, kept) = back_up(&storage, &key, "head -c 12000000 /dev/zero");
    assert_eq!(result.unwrap(), Some(JobProblem::UploadRefused));
    assert_eq!(status.bytes, 5 * 1024 * 1024);
    assert!(!kept.contains("planted") && !kept.contains("http"), "{kept}");

    let storage = Storage::new([]);
    assert!(
        back_up(&storage, &key, "head -c 100000 /dev/zero; kill -9 $$")
            .1
            .is_err()
    );
    assert!(storage.object().is_empty());
}

/// What storage has, without its two covers.
fn unpacked(storage: &Storage, key: &age::x25519::Identity) -> String {
    let object = storage.object();
    let opened = age::Decryptor::new(&object[..]).unwrap();
    let opened = opened.decrypt(std::iter::once(key as _)).unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(opened).read_to_string(&mut text).unwrap();
    text
}

const MYSQL_ROWS: &str =
    "echo '-- MySQL dump 10.13'; yes \"INSERT INTO t VALUES ('planted-row');\" | head -c 6000000; echo;";

#[test]
fn a_dump_of_mysql_is_packed_and_encrypted_and_names_no_account() {
    let (key, storage) = (new_key(), Storage::new([]));
    let script = format!(
        "{MYSQL_ROWS} echo '/*!50013 DEFINER=`shop`@`127.0.0.1` SQL SECURITY DEFINER */'; echo '-- Dump completed on 2026-12-24'"
    );
    let (status, result, _) = back_up_with(DatabaseKind::Mysql, &storage, &key, &script);
    assert_eq!(result.unwrap(), None);
    assert_eq!(status.bytes, storage.object().len() as u64);
    assert!(status.bytes < 600_000, "{}", status.bytes);
    let text = unpacked(&storage, &key);
    assert!(text.len() > 6_000_000 && text.starts_with("-- MySQL dump"));
    assert!(text.ends_with("\n/*!50013  SQL SECURITY DEFINER */\n-- Dump completed on 2026-12-24\n"));
}

#[test]
fn a_dump_of_mysql_without_its_last_line_is_no_backup() {
    let key = new_key();
    let end = "echo '-- Dump completed on 2026-12-24'";
    for (script, expected) in [
        // It says that all is well, and it is not.
        (MYSQL_ROWS.to_owned(), JobProblem::DumpFailed),
        (format!("{MYSQL_ROWS} {end}; echo more"), JobProblem::DumpFailed),
        (format!("{MYSQL_ROWS} {end}; exit 2"), JobProblem::DumpFailed),
        ("exit 0".into(), JobProblem::DumpFailed),
        (
            format!(
                "{MYSQL_ROWS} echo 'mysqldump: Error 1412: Table definition has changed, please retry transaction when dumping table `t` at row: 0' >&2; exit 3"
            ),
            JobProblem::TableChanged,
        ),
        (
            "echo 'mysqldump: Error in field count for table: `t` !  Aborting.' >&2; exit 3".into(),
            JobProblem::TableChanged,
        ),
    ] {
        let storage = Storage::new([]);
        let (_, result, _) = back_up_with(DatabaseKind::Mysql, &storage, &key, &script);
        assert_eq!(result.unwrap(), Some(expected), "{script}");
        assert!(storage.object().is_empty(), "{script}");
    }
    // Killed, or storage says no in the middle.
    let storage = Storage::new([]);
    let killed = format!("{MYSQL_ROWS} kill -9 $$");
    assert!(back_up_with(DatabaseKind::Mysql, &storage, &key, &killed).1.is_err());
    assert!(storage.object().is_empty());
    let storage = Storage::new([Act::Accept, Act::Answer(403)]);
    let random = "head -c 14000000 /dev/urandom";
    let (_, result, _) = back_up_with(DatabaseKind::Mysql, &storage, &key, random);
    assert_eq!(result.unwrap(), Some(JobProblem::UploadRefused));
}

#[test]
fn a_public_key_with_a_typing_mistake_starts_nothing() {
    let fixture = Fixture::new();
    let mut request = request(&id(NEW, 1));
    let storage = Storage::new([]);
    request.work = JobWork::BackUp {
        database: database(),
        upload: storage.upload(&format!("age1{}", "q".repeat(58)), 1),
    };
    let start = fixture.jobs().start(&serde_json::to_vec(&request).unwrap());
    assert_eq!(start.unwrap_err().to_string(), "Invalid public key");
    assert_eq!((fixture.started(), fixture.kept()), (0, String::new()));
}

#[test]
fn a_postgresql_dump_asks_only_postgresql() {
    let fixture = Fixture::new();
    let mut status = restore::tests::status(&id(NEW, 1));
    status.kind = JobKind::MeasureDump;
    let result = fixture.jobs().dump(&mut status, &database(), None).unwrap();
    assert_eq!(result, Some(JobProblem::DumpFailed));
    assert_eq!(*fixture.server.calls.borrow(), ["/usr/bin/pg_lsclusters --no-header"]);
}

#[test]
fn the_dump_uses_the_servers_own_version() {
    let command = pg_dump("18", "shop");
    let args: Vec<_> = command.get_args().map(|arg| arg.to_str().unwrap()).collect();
    assert_eq!(
        args[..4],
        ["-u", "postgres", "--", "/usr/lib/postgresql/18/bin/pg_dump"]
    );
    assert_eq!(args[args.len() - 2..], ["--dbname", "shop"]);
    assert!(args.contains(&"--lock-wait-timeout=60s") && args.contains(&"--compress=zstd"));
}

#[test]
fn postgresql_15_cannot_compress_with_zstd() {
    let command = pg_dump("15", "shop");
    assert!(command.get_args().any(|arg| arg == "--format=custom"));
    assert!(!command.get_args().any(|arg| arg.to_string_lossy().contains("compress")));
}
