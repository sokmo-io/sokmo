//! One-click update of the panel: who may start it, what waits for it, and how every ending is told.

use crate::support;

use std::sync::{Arc, Mutex};

use app::actions::panel_updates;
use app::jobs::StartPanelUpdate;
use app::models::{AuditLog, Membership, PanelRelease, PanelUpdate, PanelUpdateStatus, Team, TeamRole, User};
use app::services::panel_updater::PanelUpdater;
use laravel::db;
use laravel::http::client;
use laravel::model::{create, joined, update};
use laravel::process::{self, ProcessFake};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;

use PanelUpdateStatus::{Cancelled, Failed, Running, Succeeded, Waiting};

const NEWER: &str = "v99.1.0";

/// The updater's side: a socket with one answer for every request, and its two files.
struct Server {
    directory: tempfile::TempDir,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn new(app: &Application, answer: &'static str) -> laravel::Result<Self> {
        // Short, because a socket path has a limit of about 100 bytes.
        let directory = tempfile::Builder::new().prefix("sokmo").tempdir_in("/tmp")?;
        let listener = UnixListener::bind(directory.path().join("socket"))?;
        std::fs::write(directory.path().join("boot_id"), "boot-1\n")?;
        app.swap(PanelUpdater::in_directory(directory.path().to_owned()));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = requests.clone();
        laravel::task::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut line = String::new();
                let _ = BufReader::new(&mut stream).read_line(&mut line).await;
                seen.lock().unwrap().push(line);
                let _ = stream.write_all(answer.as_bytes()).await;
            }
        });
        Ok(Self { directory, requests })
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }

    fn report(&self, changes: Value) -> laravel::Result<()> {
        let now = laravel::now().timestamp().as_second();
        let mut report = json!({
            "from": "v0.1.0", "to": NEWER, "state": "running", "step": "download", "serving": "v0.1.0",
            "boot_id": "boot-1", "started_at": now, "updated_at": now,
        });
        for (key, value) in changes.as_object().unwrap() {
            report[key] = value.clone();
        }
        std::fs::write(self.directory.path().join("status.json"), report.to_string())?;
        Ok(())
    }

    fn log(&self, text: &str) -> laravel::Result<()> {
        Ok(std::fs::write(self.directory.path().join("log"), text)?)
    }

    fn updater(&self) -> PanelUpdater {
        PanelUpdater::in_directory(self.directory.path().to_owned())
    }
}

async fn found(version: &str) -> laravel::Result<()> {
    let mut release = PanelRelease::current().await?;
    update!(release {
        version: Some(version),
        notes: Some("Faster deploys."),
    })
    .await?;
    Ok(())
}

async fn run(status: PanelUpdateStatus) -> laravel::Result<PanelUpdate> {
    create!(PanelUpdate {
        from_version: "v0.1.0",
        to_version: NEWER,
        status,
        queues_paused: status == Running,
        started_at: (status == Running).then(|| laravel::now().timestamp()),
    })
    .await
}

async fn latest() -> laravel::Result<PanelUpdate> {
    PanelUpdate::query()
        .order_by(PanelUpdate::id.desc())
        .first_or_fail()
        .await
}

async fn diary() -> laravel::Result<Vec<(String, String, String)>> {
    let entries = AuditLog::query()
        .filter(AuditLog::action.eq("panel.update"))
        .order_by(AuditLog::id)
        .get()
        .await?;
    Ok(entries
        .into_iter()
        .map(|entry| (entry.actor_name, entry.target, entry.result))
        .collect())
}

fn queue_commands(processes: &ProcessFake) -> Vec<String> {
    let commands = processes.ran();
    commands
        .iter()
        .filter_map(|process| process.command().split_once(" queue:"))
        .map(|(_, command)| command.to_owned())
        .collect()
}

const PAUSED: [&str; 2] = ["pause high", "pause maintenance"];
const RESUMED: [&str; 4] = [
    "pause high",
    "pause maintenance",
    "continue high",
    "continue maintenance",
];

fn entry(actor: &str, result: &str) -> (String, String, String) {
    (actor.into(), NEWER.into(), result.into())
}

fn release(tag: &str, prerelease: bool, draft: bool) -> Value {
    json!({
        "tag_name": tag, "draft": draft, "prerelease": prerelease, "body": format!("Notes of {tag}"),
        "published_at": "2026-12-20T08:00:00Z",
    })
}

async fn start(app: &Application, user: &User, version: &str) -> TestResponse {
    app.post("/settings/about/update")
        .acting_as(user)
        .with_session(json!({ "security.confirmed_at": laravel::now().timestamp().as_second() }))
        .json(json!({ "version": version }))
        .await
}

#[laravel::test]
async fn the_newest_panel_release_is_found_between_other_releases(app: Application) -> laravel::Result<()> {
    let (owner, _) = support::owner().await?;
    let http = client::fake().with(
        "api.github.com/repos/sokmo-io/sokmo/releases*",
        json!([
            release("agent-v100.0.0", false, false),
            release("v99.2.0-rc.1", true, false),
            release("v99.3.0", false, true),
            release("v9.9.9", false, false),
            release(NEWER, false, false),
            release("v99.0.12", false, false),
        ]),
    );
    app.post("/settings/about/checks")
        .acting_as(&owner)
        .await
        .assert_redirect();
    // The list, and the two signed files of the newest one.
    http.assert_sent_count(3);
    let known = PanelRelease::current().await?;
    assert_eq!(known.version.as_deref(), Some(NEWER));
    assert_eq!(known.notes.as_deref(), Some("Notes of v99.1.0"));
    assert!(known.checked_at.is_some());

    let page = app.get("/settings/about").acting_as(&owner).await;
    page.assert_inertia()
        .equals("updates.release.version", NEWER)
        .equals(
            "updates.release.url",
            "https://github.com/sokmo-io/sokmo/releases/tag/v99.1.0",
        )
        .equals("panel_release.version", NEWER)
        .equals("panel_release.security", Value::Null);
    Ok(())
}

#[laravel::test]
async fn an_older_or_equal_release_is_not_offered(app: Application) -> laravel::Result<()> {
    let (owner, _) = support::owner().await?;
    for version in ["v0.0.1".to_owned(), panel_updates::running_version()] {
        found(&version).await?;
        app.get("/settings/about")
            .acting_as(&owner)
            .await
            .assert_inertia()
            .equals("updates.release", Value::Null)
            .equals("panel_release", Value::Null);
    }
    Ok(())
}

#[laravel::test]
async fn a_failed_check_keeps_what_was_known(app: Application) -> laravel::Result<()> {
    let (owner, _) = support::owner().await?;
    found(NEWER).await?;
    let _http = client::fake().with("api.github.com/*", 403);
    app.post("/settings/about/checks")
        .acting_as(&owner)
        .await
        .assert_redirect();
    let known = PanelRelease::current().await?;
    assert_eq!(known.version.as_deref(), Some(NEWER));
    assert!(known.check_error.is_some());
    Ok(())
}

#[laravel::test]
async fn the_daily_check_can_be_turned_off(app: Application) -> laravel::Result<()> {
    let (owner, _) = support::owner().await?;
    let http = client::fake().with("api.github.com/*", json!([]));
    app.put("/settings/about/checks")
        .acting_as(&owner)
        .json(json!({ "check_daily": false }))
        .await
        .assert_redirect();
    panel_updates::check_daily().await?;
    http.assert_nothing_sent();
    app.put("/settings/about/checks")
        .acting_as(&owner)
        .json(json!({ "check_daily": true }))
        .await
        .assert_redirect();
    panel_updates::check_daily().await?;
    http.assert_sent_count(1);
    Ok(())
}

#[laravel::test]
async fn only_an_owner_of_the_first_team_looks_after_the_panel(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let _server = Server::new(&app, "accepted\n")?;
    let (owner, first) = support::owner().await?;
    found(NEWER).await?;
    let mut admin = User::factory().create().await?;
    update!(admin {
        current_team_id: first.id
    })
    .await?;
    admin
        .teams()
        .attach((&first, joined!(Membership { role: TeamRole::Admin })))
        .await?;
    // Anyone can make a team and own it.
    let (stranger, _) = support::owner().await?;
    for user in [&admin, &stranger] {
        start(&app, user, NEWER).await.assert_forbidden();
        app.get("/settings/about/update")
            .acting_as(user)
            .await
            .assert_forbidden();
        app.delete("/settings/about/update")
            .acting_as(user)
            .await
            .assert_forbidden();
        app.post("/settings/about/checks")
            .acting_as(user)
            .await
            .assert_forbidden();
        app.put("/settings/about/checks")
            .acting_as(user)
            .json(json!({ "check_daily": false }))
            .await
            .assert_forbidden();
        app.post("/settings/about/dismissals")
            .acting_as(user)
            .json(json!({ "version": NEWER }))
            .await
            .assert_forbidden();
        app.get("/settings/about")
            .acting_as(user)
            .await
            .assert_inertia()
            .equals("updates", Value::Null)
            .equals("panel_release", Value::Null);
    }
    queue.assert_nothing_pushed();

    // The owner keeps the right while working in another team.
    let mut owner = owner;
    let second = Team::factory().create().await?;
    owner
        .teams()
        .attach((&second, joined!(Membership { role: TeamRole::Viewer })))
        .await?;
    update!(owner {
        current_team_id: second.id
    })
    .await?;
    start(&app, &owner, NEWER).await.assert_redirect();
    queue.assert_pushed::<StartPanelUpdate>();
    Ok(())
}

#[laravel::test]
async fn starting_asks_to_confirm_first_and_takes_only_the_newest_version(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let _server = Server::new(&app, "accepted\n")?;
    let (owner, _) = support::owner().await?;
    found(NEWER).await?;
    app.post("/settings/about/update")
        .acting_as(&owner)
        .json(json!({ "version": NEWER }))
        .await
        .assert_status(423);
    for version in ["v99.0.0", "v0.0.1", "latest", "v99.1.0; reboot"] {
        start(&app, &owner, version).await.assert_invalid(&["version"]);
    }
    assert_eq!(PanelUpdate::query().count().await?, 0);

    start(&app, &owner, NEWER).await.assert_redirect();
    start(&app, &owner, NEWER).await.assert_invalid(&["version"]);
    assert_eq!(latest().await?.status, Waiting);
    Ok(())
}

#[laravel::test]
async fn a_server_without_the_updater_says_so(app: Application) -> laravel::Result<()> {
    let empty = tempfile::tempdir()?;
    app.swap(PanelUpdater::in_directory(empty.path().to_owned()));
    let (owner, _) = support::owner().await?;
    found(NEWER).await?;
    app.get("/settings/about")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("updates.updater_installed", false);
    start(&app, &owner, NEWER).await.assert_invalid(&["version"]);
    Ok(())
}

#[laravel::test]
async fn it_holds_deploys_back_and_then_hands_the_version_over(app: Application) -> laravel::Result<()> {
    let processes = process::fake();
    let server = Server::new(&app, "accepted\n")?;
    run(Waiting).await?;

    app.job(StartPanelUpdate).await.assert_released_after(3.seconds());
    assert_eq!(queue_commands(&processes), PAUSED);
    assert!(latest().await?.queues_paused);
    assert!(server.requests().is_empty());

    app.job(StartPanelUpdate).await.assert_succeeded();
    assert_eq!(server.requests(), ["v99.1.0\n"]);
    let started = latest().await?;
    assert_eq!(started.status, Running);
    assert!(started.started_at.is_some());
    assert_eq!(queue_commands(&processes), PAUSED);

    app.job(StartPanelUpdate).await.assert_succeeded();
    assert_eq!(server.requests().len(), 1);
    Ok(())
}

#[laravel::test]
async fn a_refusal_ends_it_and_lets_deploys_go_on(app: Application) -> laravel::Result<()> {
    let processes = process::fake();
    let _server = Server::new(&app, "refused busy\n")?;
    support::owner().await?;
    run(Waiting).await?;
    app.job(StartPanelUpdate).await.assert_released_after(3.seconds());
    app.job(StartPanelUpdate).await.assert_succeeded();
    let ended = latest().await?;
    assert_eq!(ended.status, Failed);
    assert!(ended.error.unwrap().starts_with("Another update or install runs"));
    assert!(!ended.queues_paused);
    assert_eq!(queue_commands(&processes), RESUMED);
    assert_eq!(diary().await?, [entry("Sokmo", "failed")]);
    Ok(())
}

#[laravel::test]
async fn a_pause_that_failed_is_tried_again_before_anything_starts(app: Application) -> laravel::Result<()> {
    let _processes = process::fake().with(
        "* queue:pause high",
        process::sequence([process::result().exit_code(1), process::result()]),
    );
    let server = Server::new(&app, "accepted\n")?;
    run(Waiting).await?;
    let _ = app.job(StartPanelUpdate).await;
    app.job(StartPanelUpdate).await.assert_released_after(3.seconds());
    assert!(server.requests().is_empty());
    app.job(StartPanelUpdate).await.assert_succeeded();
    assert_eq!(server.requests().len(), 1);
    Ok(())
}

#[laravel::test]
async fn an_update_in_line_can_be_cancelled_but_a_running_one_cannot(app: Application) -> laravel::Result<()> {
    let processes = process::fake();
    let server = Server::new(&app, "accepted\n")?;
    let (owner, _) = support::owner().await?;
    run(Waiting).await?;
    app.job(StartPanelUpdate).await.assert_released_after(3.seconds());
    app.delete("/settings/about/update")
        .acting_as(&owner)
        .await
        .assert_redirect();
    assert_eq!(latest().await?.status, Cancelled);
    assert_eq!(queue_commands(&processes), RESUMED);
    assert_eq!(diary().await?, [entry(&owner.name, "cancelled")]);
    app.job(StartPanelUpdate).await.assert_succeeded();
    assert!(server.requests().is_empty());

    run(Running).await?;
    app.delete("/settings/about/update")
        .acting_as(&owner)
        .await
        .assert_redirect();
    assert_eq!(latest().await?.status, Running);
    Ok(())
}

/// The commands of a cleanup and of the next update take turns, so the queues stay as the newer one wants.
#[laravel::test]
async fn a_late_cleanup_does_not_let_the_queues_of_a_newer_update_go(app: Application) -> laravel::Result<()> {
    let processes = process::fake();
    let server = Server::new(&app, "accepted\n")?;
    let mut old = run(Waiting).await?;
    update!(old {
        status: Cancelled,
        queues_paused: true,
        finished_at: laravel::now().minus(1.hours()).timestamp()
    })
    .await?;

    // The cleanup comes while the commands of another update still run.
    let turn = laravel::cache::lock("panel-update:queues", 1.minutes())?;
    assert!(turn.acquire().await?);
    let newer = async {
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        assert_eq!(queue_commands(&processes), Vec::<String>::new());
        let mut newer = run(Waiting).await?;
        update!(newer { queues_paused: true }).await?;
        turn.release().await
    };
    let _queue = queue::fake();
    let updater = server.updater();
    let (cleaned, released) = tokio::join!(panel_updates::follow_up(&updater), newer);
    cleaned?;
    assert!(released?);
    assert_eq!(queue_commands(&processes), Vec::<String>::new());
    assert!(!PanelUpdate::find_or_fail(old.id).await?.queues_paused);

    // And the other way round: nothing is held back between the commands of a cleanup.
    assert!(turn.acquire().await?);
    let cleanup = async {
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        assert_eq!(queue_commands(&processes), Vec::<String>::new());
        turn.release().await
    };
    let (held, released) = tokio::join!(async { app.job(StartPanelUpdate).await }, cleanup);
    held.assert_released_after(3.seconds());
    assert!(released?);
    assert_eq!(queue_commands(&processes), PAUSED);
    Ok(())
}

/// A command that hangs ends before the turn does, so no other one comes between two of the same turn.
#[laravel::test]
async fn the_commands_for_the_queues_end_within_their_turn(app: Application) -> laravel::Result<()> {
    let processes = process::fake();
    let server = Server::new(&app, "accepted\n")?;
    run(Waiting).await?;
    app.job(StartPanelUpdate).await.assert_released_after(3.seconds());
    let mut ended = run(Cancelled).await?;
    update!(ended {
        queues_paused: true,
        finished_at: laravel::now().minus(1.hours()).timestamp()
    })
    .await?;
    update!(PanelUpdate::query().filter(PanelUpdate::id.ne(ended.id)) {
        status: Cancelled,
        finished_at: laravel::now().minus(1.hours()).timestamp()
    })
    .await?;
    panel_updates::follow_up(&server.updater()).await?;
    let ran = processes.ran();
    let held = ran.iter().filter(|process| process.command().contains(" queue:"));
    let limits: Vec<_> = held.map(|process| process.timeout().unwrap()).collect();
    assert!(limits.len() >= 4);
    // Two of them, and the wait before them, fit in the minute that the job has.
    let limit = laravel::time::ExactDuration::from(std::time::Duration::from_secs(15));
    assert!(limits.iter().all(|time| *time <= limit), "{limits:?}");
    Ok(())
}

/// The job that holds the queues back has sent only its first command. The other one lands after the
/// cancellation let them go, and then its worker stops.
#[laravel::test]
async fn a_pause_that_lands_after_the_cancellation_does_not_stay(app: Application) -> laravel::Result<()> {
    let processes = process::fake();
    let server = Server::new(&app, "accepted\n")?;
    let (owner, _) = support::owner().await?;
    let mut update = run(Waiting).await?;
    update!(update { queues_paused: true }).await?;
    app.delete("/settings/about/update")
        .acting_as(&owner)
        .await
        .assert_redirect();
    assert_eq!(latest().await?.status, Cancelled);
    assert_eq!(queue_commands(&processes), RESUMED[2..], "deploys go on at once");

    // That job stops after a minute at the latest.
    app.travel(3.minutes());
    for _ in 0..2 {
        panel_updates::follow_up(&server.updater()).await?;
        let again = [&RESUMED[2..], &RESUMED[2..]].concat();
        assert_eq!(queue_commands(&processes), again, "once more, and not for ever");
        assert!(!latest().await?.queues_paused);
    }

    // What a newer update holds back stays so.
    let mut old = run(Waiting).await?;
    update!(old {
        status: Cancelled,
        queues_paused: true,
        finished_at: laravel::now().minus(1.hours()).timestamp()
    })
    .await?;
    let before = queue_commands(&processes).len();
    let mut newer = run(Waiting).await?;
    let _queue = queue::fake();
    for (holds, left) in [(false, true), (true, false)] {
        update!(newer { queues_paused: holds }).await?;
        panel_updates::follow_up(&server.updater()).await?;
        assert_eq!(PanelUpdate::find_or_fail(old.id).await?.queues_paused, left);
    }
    assert_eq!(queue_commands(&processes).len(), before);
    Ok(())
}

#[laravel::test]
async fn a_finished_update_is_recorded_and_deploys_go_on(app: Application) -> laravel::Result<()> {
    let processes = process::fake();
    let server = Server::new(&app, "")?;
    let (owner, _) = support::owner().await?;
    let mut update = run(Running).await?;
    update!(update {
        user_id: Some(owner.id)
    })
    .await?;
    server.report(json!({ "step": "migrate" }))?;
    server.log("[info] Running migrations\n")?;
    panel_updates::follow_up(&server.updater()).await?;
    assert_eq!(latest().await?.status, Running);
    let page: Value = app.get("/settings/about/update").acting_as(&owner).await.json();
    assert_eq!(page["status"], "running");
    assert_eq!(page["step"], "migrate");
    assert_eq!(page["log"], "[info] Running migrations\n");

    server.report(json!({ "state": "succeeded", "step": "health", "serving": NEWER }))?;
    // The page knows before the scheduler has written it down.
    let page: Value = app.get("/settings/about/update").acting_as(&owner).await.json();
    assert_eq!(page["status"], "succeeded");
    panel_updates::follow_up(&server.updater()).await?;
    let ended = latest().await?;
    assert_eq!((ended.status, ended.queues_paused), (Succeeded, false));
    assert_eq!(queue_commands(&processes), RESUMED[2..]);
    assert_eq!(diary().await?, [entry(&owner.name, "succeeded")]);
    Ok(())
}

#[laravel::test]
async fn a_failed_update_keeps_its_step_and_log(app: Application) -> laravel::Result<()> {
    let _processes = process::fake();
    let server = Server::new(&app, "")?;
    support::owner().await?;
    run(Running).await?;
    server.report(json!({ "state": "failed", "step": "migrate" }))?;
    server.log("[err] Migrations failed.\n")?;
    panel_updates::follow_up(&server.updater()).await?;
    let ended = latest().await?;
    assert_eq!(ended.status, Failed);
    assert_eq!(ended.step.as_deref(), Some("migrate"));
    assert_eq!(ended.error.as_deref(), Some("The update stopped. v0.1.0 is running."));
    assert_eq!(ended.log.as_deref(), Some("[err] Migrations failed.\n"));
    Ok(())
}

#[laravel::test]
async fn a_failure_after_the_switch_names_the_version_that_runs(app: Application) -> laravel::Result<()> {
    let _processes = process::fake();
    let server = Server::new(&app, "")?;
    support::owner().await?;
    run(Running).await?;
    server.report(json!({ "state": "failed", "step": "health", "serving": NEWER }))?;
    panel_updates::follow_up(&server.updater()).await?;
    let problem = format!(
        "{NEWER} is running, but the last steps did not finish. Run the installer over SSH once to finish them."
    );
    assert_eq!(latest().await?.error, Some(problem));
    Ok(())
}

#[laravel::test]
async fn an_update_never_stays_running_for_ever(app: Application) -> laravel::Result<()> {
    let _processes = process::fake();
    let server = Server::new(&app, "")?;
    support::owner().await?;
    let updater = server.updater();

    // The updater never wrote anything, or only about an older run.
    for old_report in [false, true] {
        app.travel_to("2026-12-22T12:00:00Z".parse::<Timestamp>()?);
        if old_report {
            server.report(json!({ "state": "succeeded" }))?;
            app.travel(1.hour());
        }
        run(Running).await?;
        panel_updates::follow_up(&updater).await?;
        assert_eq!(latest().await?.status, Running);
        app.travel(3.minutes());
        panel_updates::follow_up(&updater).await?;
        assert_eq!(latest().await?.status, Failed);
    }

    // The server restarted halfway: it gets a few minutes to go back by itself.
    app.travel_to("2026-12-22T15:00:00Z".parse::<Timestamp>()?);
    run(Running).await?;
    server.report(json!({ "step": "restart", "boot_id": "boot-0" }))?;
    app.travel(4.minutes());
    panel_updates::follow_up(&updater).await?;
    assert_eq!(latest().await?.status, Running);
    app.travel(2.minutes());
    panel_updates::follow_up(&updater).await?;
    assert_eq!(
        latest().await?.error.as_deref(),
        Some("The server restarted during the update.")
    );

    // The updater hangs.
    run(Running).await?;
    server.report(json!({ "step": "prepare" }))?;
    app.travel(59.minutes());
    panel_updates::follow_up(&updater).await?;
    assert_eq!(latest().await?.status, Running);
    app.travel(2.minutes());
    panel_updates::follow_up(&updater).await?;
    assert_eq!(latest().await?.status, Failed);
    Ok(())
}

/// A disk that was full when the updater wrote its last words.
#[laravel::test]
async fn a_report_that_cannot_be_read_does_not_hold_deploys_back_for_ever(app: Application) -> laravel::Result<()> {
    let processes = process::fake();
    let server = Server::new(&app, "")?;
    let (owner, _) = support::owner().await?;
    let updater = server.updater();
    for damaged in [Some(""), Some("{\"from\":\"v0.1.0\",\"to\""), None] {
        run(Running).await?;
        match damaged {
            Some(text) => std::fs::write(server.directory.path().join("status.json"), text)?,
            // Whole, with a time that does not exist.
            None => server.report(json!({ "updated_at": i64::MAX }))?,
        }
        app.travel(59.minutes());
        panel_updates::follow_up(&updater).await?;
        assert_eq!(latest().await?.status, Running);
        app.get("/settings/about").acting_as(&owner).await.assert_ok();
        app.travel(2.minutes());
        panel_updates::follow_up(&updater).await?;
        let ended = latest().await?;
        assert_eq!((ended.status, ended.queues_paused), (Failed, false));
        assert!(ended.error.unwrap().contains("went silent"));
    }
    assert_eq!(queue_commands(&processes), [&RESUMED[2..]; 3].concat());
    Ok(())
}

#[laravel::test]
async fn a_waiting_update_is_queued_again_and_gives_up_after_four_hours(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let _processes = process::fake();
    let server = Server::new(&app, "")?;
    support::owner().await?;
    app.travel_to("2026-12-22T12:00:00Z".parse::<Timestamp>()?);
    run(Waiting).await?;
    panel_updates::follow_up(&server.updater()).await?;
    queue.assert_pushed::<StartPanelUpdate>();
    app.travel(5.hours());
    panel_updates::follow_up(&server.updater()).await?;
    assert_eq!(latest().await?.status, Failed);
    Ok(())
}

#[laravel::test]
async fn queues_that_could_not_resume_are_tried_again(app: Application) -> laravel::Result<()> {
    let processes = process::fake().with(
        "* queue:continue high",
        process::sequence([process::result().exit_code(1), process::result()]),
    );
    let server = Server::new(&app, "")?;
    support::owner().await?;
    run(Running).await?;
    server.report(json!({ "state": "succeeded" }))?;
    // Ending it does not fail, whatever happens to the queues.
    panel_updates::follow_up(&server.updater()).await?;
    assert_eq!(latest().await?.status, Succeeded);
    assert!(!latest().await?.queues_paused);
    assert_eq!(
        queue_commands(&processes),
        ["continue high", "continue high", "continue maintenance"]
    );
    Ok(())
}

#[laravel::test]
async fn everyone_learns_that_deploys_wait_and_a_notice_can_be_dismissed(app: Application) -> laravel::Result<()> {
    let (owner, _) = support::owner().await?;
    let (other, _) = support::member(TeamRole::Deployer).await?;
    found(NEWER).await?;
    app.post("/settings/about/dismissals")
        .acting_as(&owner)
        .json(json!({ "version": NEWER }))
        .await
        .assert_redirect();
    app.get("/")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("panel_release", Value::Null)
        .equals("panel_updating", false);
    found("v99.2.0").await?;
    app.get("/")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("panel_release.version", "v99.2.0");

    run(Waiting).await?;
    app.get("/")
        .acting_as(&other)
        .await
        .assert_inertia()
        .equals("panel_updating", true);
    Ok(())
}

#[laravel::test]
async fn a_panel_built_from_source_has_no_list_of_licences(app: Application) -> laravel::Result<()> {
    let (owner, _) = support::owner().await?;
    app.get("/settings/about")
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("licences", false);
    Ok(())
}

/// An update as a newer panel left it.
async fn unfamiliar(ended: bool) -> laravel::Result<i64> {
    let id = i64::try_from(run(Running).await?.id)?;
    db::query!("UPDATE panel_updates SET status = 'new_status' WHERE id = {id}")
        .update()
        .await?;
    if ended {
        db::query!("UPDATE panel_updates SET finished_at = updated_at WHERE id = {id}")
            .update()
            .await?;
    }
    Ok(id)
}

#[laravel::test]
async fn an_update_with_an_unfamiliar_status_stays_and_no_other_starts(app: Application) -> laravel::Result<()> {
    let processes = process::fake();
    let server = Server::new(&app, "accepted\n")?;
    let (owner, _) = support::owner().await?;
    found(NEWER).await?;
    let id = unfamiliar(false).await?;
    for state in ["running", "succeeded", "failed"] {
        server.report(json!({ "state": state }))?;
        app.travel(6.hours());
        panel_updates::follow_up(&server.updater()).await?;
    }
    app.job(StartPanelUpdate).await.assert_succeeded();
    assert!(!panel_updates::cancel(&owner).await?);
    assert_eq!(queue_commands(&processes), Vec::<String>::new());
    assert!(server.requests().is_empty());

    app.get("/")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("panel_updating", true);
    app.get("/settings/about")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("updates.last.status", "unknown");
    start(&app, &owner, NEWER).await.assert_invalid(&["version"]);
    app.assert_database_count("panel_updates", 1).await;
    app.assert_database_has(
        "panel_updates",
        json!({"id": id, "status": "new_status", "queues_paused": true, "finished_at": null}),
    )
    .await;
    Ok(())
}

#[laravel::test]
async fn an_unfamiliar_status_with_an_end_lets_deploys_go_on(app: Application) -> laravel::Result<()> {
    let processes = process::fake();
    let _queue = queue::fake();
    let server = Server::new(&app, "")?;
    let (owner, _) = support::owner().await?;
    found(NEWER).await?;
    let id = unfamiliar(true).await?;
    panel_updates::follow_up(&server.updater()).await?;
    assert_eq!(queue_commands(&processes), ["continue high", "continue maintenance"]);
    app.assert_database_has(
        "panel_updates",
        json!({"id": id, "status": "new_status", "queues_paused": false}),
    )
    .await;
    start(&app, &owner, NEWER).await.assert_redirect();
    app.assert_database_count("panel_updates", 2).await;
    Ok(())
}
