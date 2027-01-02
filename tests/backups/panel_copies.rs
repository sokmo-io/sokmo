//! The nightly copy of the panel's own database. `pg_dump` is a small script here; the real one is in
//! `panel_way_back`.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::support;

use crate::support::backups::{World, confirmed, diary, open};
use crate::support::s3::{self, ACCESS_KEY, Mode, SECRET_KEY, local_storage};
use app::actions::{panel_copies, retention};
use app::jobs::CopyPanel;
use app::models::{
    BackupKey, BackupStatus, BackupTrigger, Membership, PanelCopy, PanelCopyPlan, StorageConnection, TeamRole, User,
};
use app::notifications::{Channel, ChannelKind, ChannelSecrets, Delivery, EventType};
use app::services::panel_dump::PanelDumper;
use app::services::public_http::Resolver;
use laravel::model::{create, joined, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use tempfile::TempDir;

/// A row of the database, that nobody may read outside of it.
const ROW: &str = "a-row-of-the-panel";
/// What a real `pg_dump` can repeat when it breaks off.
const SPILLED: &str = "spilled-by-pg-dump";
/// Three parts.
const WHOLE: &str = "printf 'PGDMP a-row-of-the-panel'; head -c 20000000 /dev/zero";

/// A `pg_dump` that does this.
pub(super) struct Program {
    folder: TempDir,
}

impl Program {
    pub(super) fn new(script: &str) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("pg_dump");
        let here = folder.path().display();
        let script = format!(
            "#!/bin/sh\necho \"$@\" >'{here}/arguments'\nenv >'{here}/environment'\necho $$ >'{here}/pid'\n{script}\n"
        );
        fs::write(&program, script).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        Self { folder }
    }

    pub(super) fn dumper(&self) -> PanelDumper {
        PanelDumper::with_program(self.folder.path().join("pg_dump"))
    }

    fn wrote(&self, name: &str) -> String {
        fs::read_to_string(self.folder.path().join(name)).unwrap()
    }
}

pub(super) async fn turned_on(app: Application) -> laravel::Result<World> {
    let world = World::new(app).await?;
    turn_on(&world).await?;
    Ok(world)
}

async fn turn_on(world: &World) -> laravel::Result<()> {
    let response = world
        .app
        .put("/backups/panel")
        .acting_as(&world.owner)
        .json(json!({}))
        .await;
    response.assert_redirect();
    Ok(())
}

async fn newest() -> laravel::Result<PanelCopy> {
    PanelCopy::query().order_by(PanelCopy::id.desc()).first_or_fail().await
}

async fn run(program: &Program) -> laravel::Result<PanelCopy> {
    let copy = newest().await?;
    panel_copies::run(&program.dumper(), &Resolver::default(), copy.id).await?;
    PanelCopy::find_or_fail(copy.id).await
}

pub(super) async fn plan() -> laravel::Result<PanelCopyPlan> {
    PanelCopyPlan::query().first_or_fail().await
}

/// The answer of the panel, which the browser may never get.
async fn answer(world: &World) -> serde_json::Value {
    let response = world
        .app
        .post("/backups/recovery-file")
        .acting_as(&world.owner)
        .with_session(confirmed())
        .json(json!({}))
        .await;
    response.assert_ok().assert_header("cache-control", "no-store");
    let body = response.json();
    let name = body["name"].as_str().unwrap();
    assert!(
        name.starts_with("sokmo-recovery-file-") && name.ends_with(".txt"),
        "{name}"
    );
    // The steps in the file use the name that it has.
    let content = body["content"].as_str().unwrap();
    assert_eq!(
        content.matches("sokmo-recovery-file").count(),
        content.matches(name).count()
    );
    assert!(content.contains(&format!("/root/{name}")));
    body
}

pub(super) async fn download(world: &World) -> String {
    let body = answer(world).await;
    let done = world.has("/backups/recovery-file", &body["receipt"]).await;
    done.assert_ok();
    body["content"].as_str().unwrap().to_owned()
}

pub(super) async fn page(world: &World, user: &User) -> serde_json::Value {
    let page = world.app.get("/backups").acting_as(user).await;
    json!(page.assert_inertia().page().props)["panel_copy"].clone()
}

/// Goes to the next night and lets the schedule put its copy in line.
async fn next_night(world: &World) -> laravel::Result<()> {
    world.app.travel_to(plan().await?.next_run_at.plus(1.minute()));
    panel_copies::move_along().await
}

/// Both tries of one night.
async fn failed_night(world: &World, program: &Program) -> laravel::Result<()> {
    next_night(world).await?;
    assert_eq!(run(program).await?.status, BackupStatus::Failed);
    world.app.travel(11.minutes());
    assert_eq!(run(program).await?.attempt, 2);
    Ok(())
}

/// Every file that was written lately where a program leaves such things.
fn lately_written(folder: &Path, found: &mut Vec<PathBuf>) {
    let since = SystemTime::now() - Duration::from_secs(120);
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let Ok(about) = entry.path().symlink_metadata() else {
            continue;
        };
        if about.is_dir() {
            lately_written(&entry.path(), found);
        } else if about.is_file() && about.modified().is_ok_and(|at| at > since) {
            found.push(entry.path());
        }
    }
}

/// No file has the row, apart from the script that prints it. Storage has it nowhere either.
fn assert_locked(world: &World) {
    let mut files = Vec::new();
    lately_written(&std::env::temp_dir(), &mut files);
    lately_written(Path::new("storage"), &mut files);
    let has = |bytes: &[u8]| bytes.windows(ROW.len()).any(|part| part == ROW.as_bytes());
    for file in files.iter().filter(|file| !file.ends_with("pg_dump")) {
        assert!(!fs::read(file).is_ok_and(|bytes| has(&bytes)), "{}", file.display());
    }
    let contents = world.s3.contents();
    assert!(!contents.objects.values().any(|object| has(object)));
    let mut parts = contents.uploads.values().flat_map(|(_, parts)| parts.values());
    assert!(!parts.any(|part| has(part)));
}

#[laravel::test(app = local_storage)]
async fn the_first_copy_starts_at_once_and_opens_with_the_recovery_file(app: Application) -> laravel::Result<()> {
    let world = World::new(app).await?;
    assert_eq!(page(&world, &world.owner).await["storage"], json!(null));
    turn_on(&world).await?;
    world.queue.assert_pushed::<CopyPanel>();
    let state = page(&world, &world.owner).await;
    assert_eq!((&state["active"], &state["last_good"]), (&json!(true), &json!(null)));

    let program = Program::new(WHOLE);
    let copy = run(&program).await?;
    assert_eq!(copy.status, BackupStatus::Succeeded, "{:?}", copy.error);
    assert_locked(&world);
    let key = copy.object_key.clone().unwrap();
    let release = env!("CARGO_PKG_VERSION");
    let stamp = copy.started_at.unwrap().strftime("%Y%m%dT%H%M%SZ");
    let own = copy.public_id.to_string().split_off(28);
    assert_eq!(key, format!("shop/sokmo/panel/sokmo-{stamp}-v{release}.dump.{own}.age"));
    let file = world.s3.contents().objects[&format!("/acme-files/{key}")].clone();
    assert_eq!(copy.bytes, Some(i64::try_from(file.len())?));
    assert_eq!(world.s3.contents().objects.len(), 1);

    let state = page(&world, &world.owner).await;
    assert_eq!(state["last_good"]["release"], format!("v{release}"));
    assert_eq!(
        (&state["problem"], &state["downloaded_at"]),
        (&json!(null), &json!(null))
    );
    let recovery = download(&world).await;
    // The lines of the file make the name that `ops/restore.sh` takes from the one in the bucket.
    let line = |start: &str| {
        let mut lines = recovery.lines().map(|line| line.trim_start_matches(['#', ' ']));
        lines.find(|line| line.starts_with(start)).unwrap().to_owned()
    };
    let (_, name) = key.rsplit_once('/').unwrap();
    let script = format!("file={name}\n{}\nprintf %s \"$copy\"", line("copy="));
    let said = std::process::Command::new("bash").args(["-c", &script]).output()?;
    assert_eq!(
        String::from_utf8(said.stdout)?,
        format!("sokmo-{stamp}-v{release}.dump")
    );
    let opened = open(&recovery, &file);
    assert!(opened.starts_with(b"PGDMP a-row-of-the-panel\0"));
    assert_eq!(opened.len(), "PGDMP a-row-of-the-panel".len() + 20_000_000);
    assert_ne!(page(&world, &world.owner).await["downloaded_at"], json!(null));
    // The key of the team opens no copy of the panel.
    let team_key = BackupKey::query().first_or_fail().await?;
    let opens = |key: &str| {
        let identity: age::x25519::Identity = key.parse().unwrap();
        age::Decryptor::new(&file[..])
            .unwrap()
            .decrypt(std::iter::once(&identity as _))
            .is_ok()
    };
    assert!(opens(&plan().await?.private_key) && !opens(&team_key.private_key));

    // What runs or waits at the time of the copy does not come back, and nobody is signed in by it.
    let arguments = program.wrote("arguments");
    for table in [
        "jobs",
        "job_batches",
        "job_batch_jobs",
        "sessions",
        "cache",
        "cache_locks",
    ] {
        assert!(
            arguments.contains(&format!("--exclude-table-data=public.{table}")),
            "{arguments}"
        );
    }
    assert!(
        !arguments.contains("postgres"),
        "the connection is on the command line: {arguments}"
    );
    assert!(program.wrote("environment").contains("PGDATABASE=sokmo_"));
    // The panel's own secrets are not in the environment of the program.
    assert!(!program.wrote("environment").contains("APP_KEY"));
    assert_eq!(
        diary().await?,
        [
            "panel_copy.plan succeeded",
            "panel_copy.finish succeeded",
            "recovery_file.download succeeded"
        ]
    );
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn only_the_owner_of_the_panel_reaches_the_copy_and_the_file(app: Application) -> laravel::Result<()> {
    let world = turned_on(app).await?;
    let (stranger, _) = support::owner().await?;
    let mut admin = User::factory().create().await?;
    let role = TeamRole::Admin;
    admin
        .teams()
        .attach((&world.team, joined!(Membership { role })))
        .await?;
    update!(admin {
        current_team_id: world.team.id
    })
    .await?;
    for user in [&stranger, &admin] {
        assert_eq!(page(&world, user).await, json!(null));
        for (method, path) in [
            ("PUT", "/backups/panel"),
            ("POST", "/backups/panel"),
            ("POST", "/backups/recovery-file"),
            ("PUT", "/backups/recovery-file"),
        ] {
            let request = match method {
                "PUT" => world.app.put(path),
                _ => world.app.post(path),
            };
            request
                .acting_as(user)
                .with_session(confirmed())
                .json(json!({ "receipt": "x" }))
                .await
                .assert_forbidden();
        }
    }
    assert_eq!(PanelCopy::query().count().await?, 1);
    // The owner too must say who they are.
    world
        .app
        .post("/backups/recovery-file")
        .acting_as(&world.owner)
        .json(json!({}))
        .await
        .assert_status(423);
    assert_eq!(plan().await?.downloaded_at, None);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn the_recovery_file_has_all_but_the_way_into_the_storage(app: Application) -> laravel::Result<()> {
    let mut world = World::new(app).await?;
    let mut connection = StorageConnection::find_or_fail(world.connection.id).await?;
    update!(connection {
        name: "Backblaze\nAGE-SECRET-KEY-1FALSE"
    })
    .await?;
    world.connection = connection;
    turn_on(&world).await?;
    let file = download(&world).await;

    let config = laravel::config();
    let team_key = BackupKey::query().first_or_fail().await?;
    let plan = plan().await?;
    for needed in [
        config.app.key.as_deref().unwrap(),
        &team_key.private_key,
        &plan.private_key,
        &world.s3.endpoint,
        "Bucket:   acme-files",
        "Folder:   shop/sokmo/panel/",
        "restore.sh $copy",
        // The server that step 1 switches off can have sites too.
        "First save their databases, uploaded files and .env.",
        "Connections > GitHub",
        "Send pushes here",
        "APP_CIPHER=aes-256-cbc",
        env!("CARGO_PKG_VERSION"),
    ] {
        assert!(file.contains(needed), "{needed}");
    }
    for secret in [ACCESS_KEY, SECRET_KEY] {
        assert!(!file.contains(secret), "the way into the storage is in the file");
    }
    // `age` reads every line that is no comment as a key.
    let keys: Vec<_> = file
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    assert_eq!(keys, [plan.private_key.as_str(), team_key.private_key.as_str()]);
    // Site backups may begin too: the owner has their key.
    assert!(team_key.downloaded_at.is_some());
    // The same file again, with the same keys.
    let again = download(&world).await;
    assert!(keys.iter().all(|key| again.contains(key)));
    Ok(())
}

/// At every step where a copy can break: the row says why in plain words, storage keeps nothing, and the one
/// from before is still the good one.
#[laravel::test(app = local_storage)]
async fn a_copy_that_is_not_whole_is_never_one(app: Application) -> laravel::Result<()> {
    let world = turned_on(app).await?;
    let good = run(&Program::new(WHOLE)).await?;
    let says = |text: &str| format!("echo '{text} {SPILLED}' >&2; exit 1");
    let cases = [
        (says("pg_dump: error: something"), Mode::Works, "could not read all"),
        (
            format!("{WHOLE}; {}", says("COPY users failed")),
            Mode::Works,
            "could not read all",
        ),
        (says("connection to server at"), Mode::Works, "refused pg_dump"),
        (
            says("aborting because of server version mismatch"),
            Mode::Works,
            "no pg_dump",
        ),
        (says("Query was: LOCK TABLE"), Mode::Works, "held a table"),
        ("exit 0".to_owned(), Mode::Works, "could not read all"),
        ("echo 'not a dump'".to_owned(), Mode::Works, "could not read all"),
        (WHOLE.to_owned(), Mode::RefusesAll, "may not write to"),
        (
            WHOLE.to_owned(),
            Mode::Refuses("PUT", 403, "AccessDenied"),
            "That needs PutObject",
        ),
        (WHOLE.to_owned(), Mode::Ignores(&["PUT"]), "Could not connect"),
        (WHOLE.to_owned(), Mode::FailsParts(4), "has a problem right now"),
        (WHOLE.to_owned(), Mode::ShortensParts, "did not keep the copy"),
        (WHOLE.to_owned(), Mode::FailsLate, "gone before"),
        (WHOLE.to_owned(), Mode::ChangesObjects, "did not keep the copy"),
        (
            WHOLE.to_owned(),
            Mode::RefusesParts(403, "AccessDenied"),
            "That needs ListMultipartUploadParts",
        ),
    ];
    for (script, mode, reason) in cases {
        next_night(&world).await?;
        world.s3.behave(mode);
        let before = world.s3.seen().len();
        let copy = run(&Program::new(&script)).await?;
        if mode == Mode::ShortensParts {
            // Found before storage puts them together, so there is never a file.
            let completes = |call: &String| call.starts_with("POST") && call.contains("uploadId=");
            assert!(!world.s3.seen()[before..].iter().any(completes));
        }
        assert_eq!(copy.status, BackupStatus::Failed, "{reason}");
        let error = copy.error.unwrap();
        assert!(error.contains(reason), "{error}, not {reason}");
        assert!(!error.contains(SPILLED) && !error.contains(ACCESS_KEY), "{error}");
        assert_locked(&world);
        assert_eq!(panel_copies::last_good(&plan().await?).await?.unwrap().id, good.id);

        // Once storage works again, only the good one is there.
        world.s3.behave(Mode::Works);
        world.app.travel(7.hours());
        panel_copies::tidy(&Resolver::default()).await?;
        assert_eq!(world.s3.contents().objects.len(), 1, "{reason}");
        assert!(world.s3.contents().uploads.is_empty(), "{reason}");
        assert!(!PanelCopy::find_or_fail(copy.id).await?.upload_open);
        // The second try is out of the way for the next case.
        PanelCopy::active().delete().await?;
    }
    diary().await?;
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn the_first_copy_has_the_key_of_the_backups(app: Application) -> laravel::Result<()> {
    let world = turned_on(app).await?;
    // Nothing ran yet, and nobody downloaded the file.
    assert_eq!(newest().await?.status, BackupStatus::Queued);
    let key = BackupKey::query().first_or_fail().await?;
    assert_eq!(key.team_id, world.team.id);
    assert_eq!(key.downloaded_at, None);
    assert!(download(&world).await.contains(key.private_key.as_str()));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn trouble_that_passes_costs_no_night(app: Application) -> laravel::Result<()> {
    let world = turned_on(app).await?;
    world.s3.behave(Mode::FailsParts(3));
    assert_eq!(run(&Program::new(WHOLE)).await?.status, BackupStatus::Succeeded);
    // Storage put it together, and only its answer got lost.
    next_night(&world).await?;
    world.s3.behave(Mode::CompletesInSilence);
    assert_eq!(run(&Program::new(WHOLE)).await?.status, BackupStatus::Succeeded);
    Ok(())
}

/// Whether a program with this number runs.
fn runs(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid.trim()])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success()
}

/// The worker ends in the middle, as after a crash or a restart of the server.
#[laravel::test(app = local_storage)]
async fn a_worker_that_dies_leaves_nothing_open(app: Application) -> laravel::Result<()> {
    let world = turned_on(app).await?;
    // While it reads the database, while it sends a part, and before it is put together.
    for (script, holds) in [
        (format!("printf 'PGDMP {ROW}'; exec sleep 60"), "none"),
        (WHOLE.to_owned(), "PUT"),
        (WHOLE.to_owned(), "GET"),
    ] {
        world.s3.behave(Mode::Holds(holds));
        let program = Program::new(&script);
        let copy = newest().await?;
        let dumper = program.dumper();
        let resolver = Resolver::default();
        let cut = tokio::time::timeout(
            Duration::from_secs(4),
            Box::pin(panel_copies::run(&dumper, &resolver, copy.id)),
        )
        .await;
        assert!(cut.is_err(), "it was not cut off");
        assert_locked(&world);
        let pid = program.wrote("pid");
        for _ in 0..50 {
            if !runs(&pid) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(!runs(&pid), "pg_dump still reads the database");

        world.s3.behave(Mode::Works);
        panel_copies::move_along().await?;
        let still = PanelCopy::find_or_fail(copy.id).await?;
        assert_eq!(still.status, BackupStatus::Running, "a moment of silence is no end");
        world.app.travel(11.minutes());
        panel_copies::move_along().await?;
        let lost = PanelCopy::find_or_fail(copy.id).await?;
        assert_eq!(lost.status, BackupStatus::Failed);
        assert_eq!(lost.error.as_deref(), Some("The panel stopped while it made the copy."));
        panel_copies::tidy(&Resolver::default()).await?;
        assert!(world.s3.is_empty());
        PanelCopy::active().delete().await?;
        next_night(&world).await?;
    }
    Ok(())
}

/// The panel gave the worker up, and it was only slow.
#[laravel::test(app = local_storage)]
async fn a_copy_that_was_given_up_does_not_count_later(app: Application) -> laravel::Result<()> {
    let world = turned_on(app).await?;
    let copy = newest().await?;
    let program = Program::new(&format!("{WHOLE}; sleep 3"));
    let dumper = program.dumper();
    let resolver = Resolver::default();
    let work = panel_copies::run(&dumper, &resolver, copy.id);
    let give_up = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        update!(PanelCopy::query().filter(PanelCopy::id.eq(copy.id)) {
            status: BackupStatus::Failed
        })
        .await
    };
    let (worked, gave_up) = tokio::join!(Box::pin(work), give_up);
    worked?;
    gave_up?;
    assert_eq!(PanelCopy::find_or_fail(copy.id).await?.status, BackupStatus::Failed);
    assert!(world.s3.is_empty(), "its file stays in storage");
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn it_runs_once_a_night(app: Application) -> laravel::Result<()> {
    let world = turned_on(app).await?;
    let program = Program::new(WHOLE);
    run(&program).await?;
    panel_copies::move_along().await?;
    assert_eq!(PanelCopy::query().count().await?, 1, "not before the night");
    next_night(&world).await?;
    let (one, two) = tokio::join!(
        Box::pin(panel_copies::move_along()),
        Box::pin(panel_copies::move_along())
    );
    one?;
    two?;
    assert_eq!(PanelCopy::query().count().await?, 2);
    // Two workers get the same job.
    let id = newest().await?.id;
    let (one, two) = (program.dumper(), program.dumper());
    let resolver = Resolver::default();
    let (one, two) = tokio::join!(
        Box::pin(panel_copies::run(&one, &resolver, id)),
        Box::pin(panel_copies::run(&two, &resolver, id))
    );
    one?;
    two?;
    assert_eq!(world.s3.contents().objects.len(), 2);
    // The panel was off for three nights.
    world.app.travel(3.days());
    panel_copies::move_along().await?;
    assert_eq!(PanelCopy::query().count().await?, 3);
    assert!(plan().await?.next_run_at > laravel::now().timestamp());
    Ok(())
}

async fn messages() -> laravel::Result<Vec<String>> {
    panel_copies::tell().await?;
    Delivery::query().order_by(Delivery::id).pluck(Delivery::title).await
}

async fn channel(world: &World) -> laravel::Result<()> {
    let url = "https://hooks.slack.com/services/T0/B0/alerts".to_owned();
    create!(Channel {
        team_id: world.team.id,
        kind: ChannelKind::Slack,
        name: "Alerts",
        target: "hooks.slack.com/…",
        secrets: (ChannelSecrets::Slack { url }),
        events: vec![EventType::BackupFailed, EventType::BackupMissing],
    })
    .await?;
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn failed_nights_are_told_once_and_so_is_the_end(app: Application) -> laravel::Result<()> {
    // Far from the hours of the copy, so that each one is in a night of its own.
    app.travel_to("2027-01-10T12:00:00Z".parse::<Timestamp>()?);
    let world = turned_on(app).await?;
    channel(&world).await?;
    let (works, breaks) = (Program::new(WHOLE), Program::new("exit 1"));
    run(&works).await?;
    assert!(messages().await?.is_empty());

    next_night(&world).await?;
    run(&breaks).await?;
    assert!(messages().await?.is_empty(), "it gets a second try first");
    let state = page(&world, &world.owner).await;
    assert_eq!((&state["problem"], &state["active"]), (&json!(null), &json!(true)));
    world.app.travel(11.minutes());
    run(&breaks).await?;
    assert_eq!(messages().await?, ["Copy of Sokmo failed"]);
    let sent = Delivery::query().first_or_fail().await?;
    assert_eq!(sent.team_id, world.team.id);
    let state = page(&world, &world.owner).await;
    assert_eq!(state["problem"], "pg_dump could not read all of the panel's database.");
    assert_eq!(state["without"], 1);
    assert_ne!(state["last_good"], json!(null), "the good one is still named");

    failed_night(&world, &breaks).await?;
    failed_night(&world, &breaks).await?;
    assert_eq!(messages().await?, ["Copy of Sokmo failed", "No recent copy of Sokmo"]);
    assert_eq!(page(&world, &world.owner).await["without"], 3);

    next_night(&world).await?;
    run(&works).await?;
    let all = [
        "Copy of Sokmo failed",
        "No recent copy of Sokmo",
        "Copies of Sokmo are working again",
    ];
    assert_eq!(messages().await?, all);
    world.app.travel(2.hours());
    assert_eq!(messages().await?, all, "each is said once");
    assert_eq!(page(&world, &world.owner).await["problem"], json!(null));
    Ok(())
}

/// Nothing fails, and nothing runs either.
#[laravel::test(app = local_storage)]
async fn a_queue_that_stands_still_is_told_too(app: Application) -> laravel::Result<()> {
    let world = turned_on(app).await?;
    channel(&world).await?;
    world.app.travel(47.hours());
    assert!(messages().await?.is_empty());
    world.app.travel(2.hours());
    assert_eq!(messages().await?, ["No recent copy of Sokmo"]);
    let state = page(&world, &world.owner).await;
    assert!(state["problem"].as_str().unwrap().contains("did not start"));
    Ok(())
}

/// A good copy with a file, from so many days ago.
pub(super) async fn good(world: &World, connection: &StorageConnection, days: i64) -> laravel::Result<PanelCopy> {
    let at: Timestamp = laravel::now().minus(days.days()).minus(1.minute()).timestamp();
    let key = format!("shop/sokmo/panel/{days}.dump.age");
    let path = format!("/acme-files/{key}");
    world.s3.contents().objects.insert(path, b"file".to_vec());
    create!(PanelCopy {
        storage_connection_id: Some(connection.id),
        trigger: BackupTrigger::Schedule,
        actor: "The schedule",
        status: BackupStatus::Succeeded,
        release: "v0.1.0",
        object_key: Some(key),
        bytes: Some(4_i64),
        started_at: Some(at),
        finished_at: Some(at),
    })
    .await
}

/// How many days old the copies are that are still there. Rows and files agree.
pub(super) async fn left(world: &World) -> laravel::Result<Vec<i64>> {
    let rows = PanelCopy::good().get().await?;
    let contents = world.s3.contents();
    let mut days = Vec::new();
    for row in &rows {
        let key = row.object_key.as_deref().unwrap();
        assert!(contents.objects.contains_key(&format!("/acme-files/{key}")));
        let age = laravel::now().timestamp().duration_since(row.started_at.unwrap());
        days.push(age.as_hours() / 24);
    }
    assert_eq!(contents.objects.len(), rows.len());
    Ok(days)
}

/// Turned on, and without the first copy.
pub(super) async fn world_with(app: Application, days: &[i64]) -> laravel::Result<World> {
    let world = turned_on(app).await?;
    PanelCopy::active().delete().await?;
    for days in days {
        good(&world, &world.connection, *days).await?;
    }
    Ok(world)
}

#[laravel::test(app = local_storage)]
async fn old_copies_go_and_the_last_three_stay(app: Application) -> laravel::Result<()> {
    let world = world_with(app, &[0, 1, 2, 13, 15, 40]).await?;
    panel_copies::tidy(&Resolver::default()).await?;
    assert_eq!(left(&world).await?, [0, 1, 2, 13]);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn the_last_three_good_copies_stay_whatever_their_age(app: Application) -> laravel::Result<()> {
    let world = world_with(app, &[1, 30, 40, 50, 60]).await?;
    panel_copies::tidy(&Resolver::default()).await?;
    assert_eq!(left(&world).await?, [1, 30, 40]);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn nothing_goes_while_the_copies_do_not_work(app: Application) -> laravel::Result<()> {
    let days = [3, 15, 20, 30, 40];
    let world = world_with(app, &days).await?;
    panel_copies::tidy(&Resolver::default()).await?;
    assert_eq!(left(&world).await?, days, "the newest is too old");

    good(&world, &world.connection, 0).await?;
    let mut plan = plan().await?;
    update!(plan {
        failing_since: Some(laravel::now().timestamp())
    })
    .await?;
    panel_copies::tidy(&Resolver::default()).await?;
    assert_eq!(left(&world).await?.len(), 6, "they fail since then");

    // The new ones go elsewhere, and none has arrived there.
    let other = s3::connection(&world.team, &world.s3.endpoint).await?;
    update!(plan {
        failing_since: None::<Timestamp>,
        storage_connection_id: Some(other.id),
    })
    .await?;
    panel_copies::tidy(&Resolver::default()).await?;
    assert_eq!(left(&world).await?.len(), 6, "there is none in the new place");
    good(&world, &other, 1).await?;
    panel_copies::tidy(&Resolver::default()).await?;
    assert_eq!(left(&world).await?, [0, 1, 3]);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_copy_that_storage_does_not_delete_stays_known(app: Application) -> laravel::Result<()> {
    let world = world_with(app, &[0, 1, 2, 20]).await?;
    world.s3.behave(Mode::RefusesAll);
    panel_copies::tidy(&Resolver::default()).await?;
    assert_eq!(left(&world).await?, [0, 1, 2, 20], "its file is there");
    panel_copies::tidy(&Resolver::default()).await?;
    assert_eq!(
        world.s3.seen().iter().filter(|call| call.starts_with("DELETE")).count(),
        1
    );

    world.app.travel(7.hours());
    world.s3.behave(Mode::DeletesInSilence);
    panel_copies::tidy(&Resolver::default()).await?;
    let unsure = PanelCopy::query().filter(PanelCopy::status.eq(BackupStatus::Expired));
    assert_eq!(unsure.count().await?, 1, "nobody knows, so it is no good copy");
    world.app.travel(7.hours());
    world.s3.behave(Mode::Works);
    panel_copies::tidy(&Resolver::default()).await?;
    assert_eq!(PanelCopy::query().count().await?, 3);
    Ok(())
}

/// Storage did not say whether it deleted this one. Its file may be there, and may soon be needed.
#[laravel::test(app = local_storage)]
async fn a_copy_on_its_way_out_stays_while_the_new_ones_fail(app: Application) -> laravel::Result<()> {
    let world = world_with(app, &[0, 1, 2, 20]).await?;
    world.s3.behave(Mode::DeletesInSilence);
    panel_copies::tidy(&Resolver::default()).await?;
    let gone = || PanelCopy::query().filter(PanelCopy::status.eq(BackupStatus::Expired));
    let fails = async |since: Option<Timestamp>| {
        let mut plan = plan().await?;
        update!(plan { failing_since: since }).await?;
        world.app.travel(7.hours());
        let calls = world.s3.seen().len();
        panel_copies::tidy(&Resolver::default()).await?;
        laravel::Result::<_>::Ok((gone().count().await?, world.s3.seen().len() - calls))
    };
    world.s3.behave(Mode::Works);
    assert_eq!(fails(Some(laravel::now().timestamp())).await?, (1, 0));
    assert_eq!(fails(None).await?, (0, 1));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn the_storage_of_the_copies_is_kept_and_no_site_gets_it(app: Application) -> laravel::Result<()> {
    let world = world_with(app, &[0]).await?;
    let path = format!("/storage/{}", world.connection.public_id);
    let remove = || {
        world
            .app
            .delete(&path)
            .acting_as(&world.owner)
            .with_session(confirmed())
    };
    remove().await.assert_invalid(&["storage"]);
    let moved = json!({
        "name": "Backups", "endpoint": world.s3.endpoint, "region": "eu-west-1", "bucket": "another",
        "prefix": "shop", "access_key": "", "secret_key": "",
    });
    let change = world.app.put(&path).acting_as(&world.owner).with_session(confirmed());
    change.json(moved).await.assert_invalid(&["bucket"]);
    world
        .app
        .post(format!("/sites/{}/storage", world.site.public_id))
        .acting_as(&world.owner)
        .json(json!({ "connection": world.connection.public_id }))
        .await
        .assert_invalid(&["connection"]);
    // Without a copy in it, it may go. The page then asks for a storage again.
    PanelCopy::query().delete().await?;
    remove().await.assert_redirect();
    assert_eq!(page(&world, &world.owner).await["storage"], json!(null));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn another_storage_asks_for_a_new_recovery_file(app: Application) -> laravel::Result<()> {
    let world = turned_on(app).await?;
    run(&Program::new(WHOLE)).await?;
    download(&world).await;
    let other = s3::connection(&world.team, &world.s3.endpoint).await?;
    let choose = |body: serde_json::Value| world.app.put("/backups/panel").acting_as(&world.owner).json(body);
    choose(json!({})).await.assert_invalid(&["storage"]);
    let (_, strangers) = support::owner().await?;
    let foreign = s3::connection(&strangers, &world.s3.endpoint).await?;
    choose(json!({ "storage": foreign.public_id }))
        .await
        .assert_invalid(&["storage"]);
    // The same one again changes nothing.
    choose(json!({ "storage": world.connection.public_id }))
        .await
        .assert_redirect();
    assert_eq!(page(&world, &world.owner).await["file_outdated"], json!(null));
    assert_eq!(PanelCopy::query().count().await?, 1);

    // With the same bucket and folder the file would still be right.
    let mut other = other;
    update!(other { prefix: Some("second") }).await?;
    let public_key = plan().await?.public_key;
    let wrong_place = async || page(&world, &world.owner).await["file_outdated"].clone();
    choose(json!({ "storage": other.public_id })).await.assert_redirect();
    assert_eq!(wrong_place().await, "place");
    assert_eq!(plan().await?.public_key, public_key);
    let copy = newest().await?;
    assert_eq!(copy.storage_connection_id, Some(other.id));
    assert_eq!(copy.status, BackupStatus::Queued);
    download(&world).await;
    assert_eq!(wrong_place().await, json!(null));
    Ok(())
}

/// The keys of the panel that the test runs with.
fn other_keys() -> Application {
    app::testing::configure()
        .with_envs([
            ("SOKMO_STORAGE_ALLOW_PRIVATE_ENDPOINTS", "true"),
            (
                "APP_PREVIOUS_KEYS",
                "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
            ),
        ])
        .create()
}

/// The file of the owner opens copies of before, and not the secrets that a new key locked.
#[laravel::test(app = other_keys)]
async fn new_keys_of_the_panel_ask_for_a_new_recovery_file(app: Application) -> laravel::Result<()> {
    let world = turned_on(app).await?;
    download(&world).await;
    let outdated = async || page(&world, &world.owner).await["file_outdated"].clone();
    assert_eq!(outdated().await, json!(null));
    // The one that was downloaded has the keys of an older `.env`.
    let mut plan = plan().await?;
    let now = plan.file_keys.clone().unwrap();
    update!(plan {
        file_keys: Some("0".repeat(64))
    })
    .await?;
    assert_eq!(outdated().await, "keys");
    let text = download(&world).await;
    assert!(text.contains("APP_PREVIOUS_KEYS=base64:AAAA"));
    assert_eq!(outdated().await, json!(null));
    plan = PanelCopyPlan::query().first_or_fail().await?;
    assert_eq!(plan.file_keys, Some(now));
    Ok(())
}

/// An answer that never came, or came in half, leaves the owner without the file.
#[laravel::test(app = local_storage)]
async fn a_file_counts_only_once_the_browser_has_it(app: Application) -> laravel::Result<()> {
    let world = turned_on(app).await?;
    let body = answer(&world).await;
    assert_eq!(plan().await?.downloaded_at, None);
    let key = BackupKey::query().first_or_fail().await?;
    assert_eq!(key.downloaded_at, None, "the key is in the file too");
    let refused = world.has("/backups/recovery-file", &json!("something else")).await;
    refused.assert_invalid(&["receipt"]);
    assert_eq!(plan().await?.downloaded_at, None);

    // The copies went elsewhere before the browser had it.
    let mut connection = StorageConnection::find_or_fail(world.connection.id).await?;
    update!(connection { prefix: Some("moved") }).await?;
    let late = world.has("/backups/recovery-file", &body["receipt"]).await;
    late.assert_invalid(&["receipt"]);
    assert_eq!(plan().await?.downloaded_at, None);

    let body = answer(&world).await;
    let done = world.has("/backups/recovery-file", &body["receipt"]).await;
    done.assert_ok();
    assert!(plan().await?.downloaded_at.is_some());
    let key = BackupKey::query().first_or_fail().await?;
    assert!(key.downloaded_at.is_some());
    Ok(())
}

/// The file leads to one folder, so the copies in another one are no way back.
#[laravel::test(app = local_storage)]
async fn another_folder_gets_a_copy_of_its_own(app: Application) -> laravel::Result<()> {
    let world = world_with(app, &[0]).await?;
    download(&world).await;
    let change = json!({
        "name": "Backups", "endpoint": world.s3.endpoint, "region": "eu-west-1", "bucket": "acme-files",
        "prefix": "elsewhere", "access_key": "", "secret_key": "",
    });
    let path = format!("/storage/{}", world.connection.public_id);
    let request = world.app.put(&path).acting_as(&world.owner).with_session(confirmed());
    request.json(change).await.assert_redirect();
    let state = page(&world, &world.owner).await;
    assert_eq!(
        (&state["file_outdated"], &state["last_good"], &state["active"]),
        (&json!("place"), &json!(null), &json!(true))
    );
    assert_eq!(newest().await?.status, BackupStatus::Queued);
    let copy = run(&Program::new(WHOLE)).await?;
    assert!(copy.object_key.unwrap().starts_with("elsewhere/sokmo/panel/"));
    assert_eq!(panel_copies::last_good(&plan().await?).await?.unwrap().id, copy.id);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_copy_that_waits_or_runs_does_not_keep_the_new_storage_empty(app: Application) -> laravel::Result<()> {
    let world = turned_on(app).await?;
    let mut others = Vec::new();
    for _ in 0..2 {
        others.push(s3::connection(&world.team, &world.s3.endpoint).await?);
    }
    let choose = async |storage: &StorageConnection| {
        let body = json!({ "storage": storage.public_id });
        let request = world.app.put("/backups/panel").acting_as(&world.owner);
        request.json(body).await.assert_redirect();
    };
    // The second try of a broken night waits for ten minutes.
    run(&Program::new("exit 1")).await?;
    let waits = newest().await?;
    assert!(waits.start_after.is_some());
    choose(&others[0]).await;
    let copy = newest().await?;
    assert_eq!((copy.id, copy.attempt, copy.start_after), (waits.id, 1, None));
    assert_eq!(copy.storage_connection_id, Some(others[0].id));

    // Also when the new place has a good one from before: nothing more goes to the old one.
    good(&world, &others[1], 0).await?;
    choose(&others[1]).await;
    let copy = PanelCopy::find_or_fail(waits.id).await?;
    assert_eq!(
        (copy.status, copy.storage_connection_id),
        (BackupStatus::Queued, Some(others[1].id))
    );
    PanelCopy::good().delete().await?;
    choose(&others[0]).await;

    // This one is on its way already. It ends where it began, well or not, and the new place gets its own.
    let storage = &others[1];
    for (script, ends) in [(WHOLE, BackupStatus::Succeeded), ("exit 1", BackupStatus::Failed)] {
        let id = newest().await?.id;
        let program = Program::new(&format!(
            "while [ ! -e \"$(dirname \"$0\")/go\" ]; do sleep 0.1; done; {script}"
        ));
        let dumper = program.dumper();
        let resolver = Resolver::default();
        let (from, to) = match ends {
            BackupStatus::Succeeded => (&others[0], storage),
            _ => (storage, &world.connection),
        };
        let work = panel_copies::run(&dumper, &resolver, id);
        let change = async {
            while PanelCopy::find_or_fail(id).await?.status != BackupStatus::Running {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            choose(to).await;
            fs::write(program.folder.path().join("go"), "").unwrap();
            Ok::<_, laravel::Error>(())
        };
        let (ran, changed) = tokio::join!(work, change);
        ran?;
        changed?;
        let ended = PanelCopy::find_or_fail(id).await?;
        assert_eq!((ended.status, ended.storage_connection_id), (ends, Some(from.id)));
        assert!(plan().await?.failing_since.is_none());
        let next = newest().await?;
        assert_eq!(
            (next.status, next.storage_connection_id),
            (BackupStatus::Queued, Some(to.id))
        );
        assert_eq!((next.attempt, next.start_after), (1, None));
    }
    Ok(())
}

/// Only a copy that arrived after the bad news is good news.
#[laravel::test(app = local_storage)]
async fn another_storage_alone_is_no_end_of_the_trouble(app: Application) -> laravel::Result<()> {
    let world = world_with(app, &[]).await?;
    channel(&world).await?;
    let other = s3::connection(&world.team, &world.s3.endpoint).await?;
    good(&world, &other, 9).await?;
    failed_night(&world, &Program::new("exit 1")).await?;
    let told = messages().await?;
    assert_eq!(told[0], "Copy of Sokmo failed");
    let request = world.app.put("/backups/panel").acting_as(&world.owner);
    let body = json!({ "storage": other.public_id });
    request.json(body).await.assert_redirect();
    world.app.travel(2.hours());
    assert_eq!(messages().await?, told, "nothing arrived there");
    let copy = newest().await?;
    assert_eq!(copy.status, BackupStatus::Queued, "the copy there is nine days old");
    run(&Program::new(WHOLE)).await?;
    assert_eq!(messages().await?.last().unwrap(), "Copies of Sokmo are working again");
    Ok(())
}

/// The connection is the only way to what a broken copy left. When that way is gone for good, it may go too.
#[laravel::test(app = local_storage)]
async fn a_storage_stays_while_parts_of_a_copy_are_in_it(app: Application) -> laravel::Result<()> {
    let world = turned_on(app).await?;
    world.s3.behave(Mode::Ignores(&["DELETE"]));
    let copy = run(&Program::new(&format!("{WHOLE}; exit 1"))).await?;
    PanelCopy::active().delete().await?;
    assert!(copy.status == BackupStatus::Failed && copy.upload_open);
    assert!(!world.s3.contents().uploads.is_empty());
    let path = format!("/storage/{}", world.connection.public_id);
    let remove = || {
        let request = world.app.delete(&path).acting_as(&world.owner);
        request.with_session(confirmed())
    };
    remove().await.assert_invalid(&["storage"]);
    let moved = json!({
        "name": "Backups", "endpoint": world.s3.endpoint, "region": "eu-west-1", "bucket": "another",
        "prefix": "shop", "access_key": "", "secret_key": "",
    });
    let change = world.app.put(&path).acting_as(&world.owner).with_session(confirmed());
    change.json(moved).await.assert_invalid(&["bucket"]);

    world.app.travel(4.days());
    remove().await.assert_redirect();
    assert_eq!(StorageConnection::query().count().await?, 0);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn the_owner_does_not_wait_for_the_second_try(app: Application) -> laravel::Result<()> {
    let world = turned_on(app).await?;
    let copy_now = || world.app.post("/backups/panel").acting_as(&world.owner).json(json!({}));
    run(&Program::new("exit 1")).await?;
    let second = newest().await?;
    assert!(second.start_after.is_some());
    copy_now().await.assert_redirect();
    assert_eq!(run(&Program::new(WHOLE)).await?.id, second.id);
    copy_now().await.assert_redirect();
    let by_hand = newest().await?;
    assert_eq!(
        (by_hand.trigger, by_hand.status),
        (BackupTrigger::Manual, BackupStatus::Queued)
    );
    assert_eq!(by_hand.actor, world.owner.name);
    update!(PanelCopy::active() {
        status: BackupStatus::Running
    })
    .await?;
    copy_now().await.assert_invalid(&["copy"]);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn failures_leave_the_history_after_a_year(app: Application) -> laravel::Result<()> {
    let world = world_with(app, &[0]).await?;
    for days in [364_i64, 367] {
        world.app.travel_to(laravel::now().minus(days.days()).timestamp());
        create!(PanelCopy {
            trigger: BackupTrigger::Schedule,
            actor: "The schedule",
            status: BackupStatus::Failed,
            release: "v0.1.0",
        })
        .await?;
        world.app.travel_to(laravel::now().plus(days.days()).timestamp());
    }
    retention::delete_old_history().await?;
    assert_eq!(PanelCopy::query().count().await?, 2);
    Ok(())
}
