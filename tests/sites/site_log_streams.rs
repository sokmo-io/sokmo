use crate::support;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use app::models::{Membership, Server, Site, Team, TeamRole, User};
use app::services::live_logs::{LiveLogs, Settings};
use app::services::remote::{Connection, Remote};
use async_trait::async_trait;
use laravel::model::{joined, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use sokmo_engine::agent::HELPER;
use sokmo_engine::{
    CommandExit, FakeHealthChecker, HealthChecker, OutputLine, RemoteCommand, Runner, RunnerError, RunningCommand,
    ServerTarget,
};
use tokio::sync::{mpsc, oneshot};
use tokio::time::sleep;

/// A server that prints what the test tells it to.
#[derive(Clone, Default)]
struct FakeServer {
    follows: Arc<Mutex<Vec<Followed>>>,
    /// What a single read of the journal prints.
    journal: Arc<Mutex<Vec<OutputLine>>>,
    reads: Arc<AtomicUsize>,
    /// ssh cannot connect.
    down: Arc<Mutex<bool>>,
}

struct Followed {
    script: String,
    lines: mpsc::Sender<OutputLine>,
    exit: Option<oneshot::Sender<Result<CommandExit, RunnerError>>>,
}

#[async_trait]
impl Runner for FakeServer {
    async fn run(&self, _: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        let journal = self.journal.lock().unwrap().clone();
        Ok(RunningCommand::finished(journal, CommandExit { code: Some(0) }))
    }

    async fn follow(&self, command: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        let (lines, line_rx) = mpsc::channel(5000);
        let (exit, exit_rx) = oneshot::channel();
        if *self.down.lock().unwrap() {
            self.follows.lock().unwrap().push(Followed {
                script: command.script.clone(),
                lines,
                exit: None,
            });
            return Ok(RunningCommand::finished(vec![], CommandExit { code: Some(255) }));
        }
        self.follows.lock().unwrap().push(Followed {
            script: command.script.clone(),
            lines,
            exit: Some(exit),
        });
        Ok(RunningCommand::new(line_rx, exit_rx))
    }
}

#[async_trait]
impl Remote for FakeServer {
    async fn scan_host_key(&self, _: &Server) -> Option<String> {
        None
    }

    async fn connect_with_timeout(&self, server: &Server, _: Option<Duration>) -> laravel::Result<Connection> {
        let target = ServerTarget {
            host: server.ip_address.to_string(),
            port: 22,
            user: server.ssh_user.clone(),
            key_path: "/tmp/sokmo-fake-key".into(),
            web_server: server.web_server.engine()?,
        };
        Ok(Connection::new(target, Arc::new(self.clone())))
    }

    fn health(&self) -> Arc<dyn HealthChecker> {
        Arc::new(FakeHealthChecker::always(200))
    }

    async fn panel_online(&self) -> bool {
        true
    }

    async fn answers_outside(&self, _: std::net::IpAddr) -> Option<bool> {
        None
    }

    async fn reaches(&self, _: std::net::SocketAddr) -> bool {
        true
    }
}

impl FakeServer {
    fn started(&self) -> usize {
        self.follows.lock().unwrap().len()
    }

    fn script(&self, follow: usize) -> String {
        self.follows.lock().unwrap()[follow].script.clone()
    }

    /// Whether the panel still holds the command.
    fn is_followed(&self, follow: usize) -> bool {
        !self.follows.lock().unwrap()[follow].lines.is_closed()
    }

    async fn wait_for(&self, follows: usize) {
        until("the follow starts", || self.started() >= follows).await;
    }

    fn says(&self, follow: usize, text: impl Into<String>) {
        let line = OutputLine::stdout(text);
        self.follows.lock().unwrap()[follow].lines.try_send(line).unwrap();
    }

    fn writes(&self, follow: usize, numbers: impl IntoIterator<Item = u32>) {
        for n in numbers {
            self.says(follow, entry(n, &format!("line {n}")));
        }
    }

    fn ends(&self, follow: usize, code: i32) {
        let mut follows = self.follows.lock().unwrap();
        let exit = follows[follow].exit.take().unwrap();
        follows[follow].lines = mpsc::channel(1).0;
        let _ = exit.send(Ok(CommandExit { code: Some(code) }));
    }
}

fn entry(n: u32, message: &str) -> String {
    json!({
        "__CURSOR": format!("s=a;i={n}"), "__REALTIME_TIMESTAMP": "1704067200000000", "MESSAGE": message
    })
    .to_string()
}

async fn until(what: &str, mut holds: impl FnMut() -> bool) {
    for _ in 0..500 {
        if holds() {
            return;
        }
        sleep(Duration::from_millis(10)).await;
    }
    panic!("not within 5 seconds: {what}");
}

fn quick() -> Settings {
    Settings {
        linger: Duration::from_millis(200),
        longest_stream: Duration::from_millis(1500),
        rights: Duration::from_millis(100),
        fresh: Duration::ZERO,
        retry: Duration::from_millis(100),
        ..Settings::default()
    }
}

/// A site on a server with this agent, and the panel with these settings.
async fn site(app: &Application, settings: Settings, agent: &str) -> laravel::Result<(FakeServer, User, Team, Site)> {
    let remote = FakeServer::default();
    app.swap_as(Arc::new(remote.clone()) as Arc<dyn Remote>);
    app.swap(LiveLogs::new(settings));
    let (user, team) = support::member(TeamRole::Viewer).await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        environment: "TOKEN=abcdef-123456"
    })
    .await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: "agent-key",
        agent_version: Some(agent),
    })
    .await?;
    Ok((remote, user, team, site))
}

fn stream(site: &Site) -> String {
    format!("/sites/{}/logs/stream?source=web", site.public_id)
}

#[derive(Debug, PartialEq)]
struct Received {
    event: String,
    id: Option<String>,
    data: serde_json::Value,
}

/// The events of a stream that is over.
fn events(response: &TestResponse) -> Vec<Received> {
    response.assert_ok();
    let body = response.text();
    let field = |event: &str, name: &str| {
        event
            .lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(": ").map(str::to_owned))
    };
    body.split("\n\n")
        .filter_map(|event| {
            Some(Received {
                event: field(event, "event")?,
                id: field(event, "id"),
                data: serde_json::from_str(&field(event, "data")?).unwrap(),
            })
        })
        .collect()
}

fn lines(events: &[Received]) -> Vec<String> {
    let of = |event: &Received| event.data["lines"].as_array().cloned().unwrap_or_default();
    let text = |line: serde_json::Value| line["msg"].as_str().unwrap().to_owned();
    events.iter().flat_map(of).map(text).collect()
}

fn states(events: &[Received]) -> Vec<String> {
    let of = |event: &Received| event.data["state"].as_str().map(str::to_owned);
    events.iter().filter_map(of).collect()
}

fn end(events: &[Received]) -> &str {
    let last = events.last().unwrap();
    assert_eq!(last.event, "end");
    last.data["reason"].as_str().unwrap()
}

#[laravel::test]
async fn five_watchers_share_one_command_that_ends_after_the_last_one_leaves(app: Application) -> laravel::Result<()> {
    let (remote, user, _, site) = site(&app, quick(), "0.15.0").await?;
    let url = stream(&site);
    let watch = || app.get(&url).acting_as(&user);
    let (a, b, c, d, e, ()) = tokio::join!(watch(), watch(), watch(), watch(), watch(), async {
        remote.wait_for(1).await;
        remote.writes(0, 1..=3);
        remote.says(0, "following");
        sleep(Duration::from_millis(300)).await;
        remote.writes(0, 4..=4);
    });
    for response in [a, b, c, d, e] {
        response.assert_header("cache-control", "no-store");
        let events = events(&response);
        assert_eq!(lines(&events), ["line 1", "line 2", "line 3", "line 4"]);
        assert_eq!(states(&events).last().unwrap(), "live");
        let with_lines = events.iter().rfind(|event| event.event == "lines").unwrap();
        assert_eq!(with_lines.id.as_deref(), Some("s=a;i=4"));
        assert_eq!(end(&events), "renew");
    }
    assert_eq!(remote.started(), 1);
    assert_eq!(remote.script(0), format!("{HELPER} journal {} web 200 follow", site.id));
    until("the command ends", || !remote.is_followed(0)).await;
    assert_eq!(laravel::resolve::<LiveLogs>().await?.followed(), 0);
    Ok(())
}

#[laravel::test]
async fn a_page_that_comes_back_in_time_goes_on_in_the_same_command(app: Application) -> laravel::Result<()> {
    let (remote, user, _, site) = site(&app, quick(), "0.15.0").await?;
    let url = stream(&site);
    laravel::task::select! {
        _ = app.get(&url).acting_as(&user) => panic!("the stream goes on"),
        () = async {
            remote.wait_for(1).await;
            remote.writes(0, 1..=2);
            remote.says(0, "following");
            sleep(Duration::from_millis(200)).await;
        } => {}
    }
    remote.writes(0, 3..=4);
    let events = events(&app.get(&url).header("last-event-id", "s=a;i=2").acting_as(&user).await);
    assert_eq!(lines(&events), ["line 3", "line 4"]);
    assert_eq!(remote.started(), 1);
    Ok(())
}

#[laravel::test]
async fn a_cut_connection_goes_on_after_the_last_entry(app: Application) -> laravel::Result<()> {
    let (remote, user, _, site) = site(&app, quick(), "0.15.0").await?;
    let (response, ()) = tokio::join!(app.get(stream(&site)).acting_as(&user), async {
        remote.wait_for(1).await;
        remote.writes(0, 1..=2);
        remote.says(0, "following");
        remote.ends(0, 255);
        remote.wait_for(2).await;
        remote.writes(1, 3..=3);
        remote.says(1, "following");
    });
    assert!(remote.script(1).ends_with("follow 's=a;i=2'"), "{}", remote.script(1));
    let events = events(&response);
    assert_eq!(lines(&events), ["line 1", "line 2", "line 3"]);
    assert!(
        states(&events).ends_with(&["silent".into(), "live".into()]),
        "{events:?}"
    );
    Ok(())
}

#[laravel::test]
async fn a_cursor_that_left_the_journal_starts_at_the_newest_lines_and_says_so(
    app: Application,
) -> laravel::Result<()> {
    let (remote, user, _, site) = site(&app, quick(), "0.15.0").await?;
    let url = format!("{}&after=s%3Da%3Bi%3D1", stream(&site));
    let (response, ()) = tokio::join!(app.get(&url).acting_as(&user), async {
        remote.wait_for(1).await;
        remote.says(0, "cursor-gone");
        remote.writes(0, 8..=9);
        remote.says(0, "following");
    });
    assert!(remote.script(0).ends_with("200 follow 's=a;i=1'"));
    let events = events(&response);
    let first = events.iter().find(|event| event.event == "lines").unwrap();
    assert_eq!(first.data["start"], "gone");
    assert_eq!(lines(&events), ["line 8", "line 9"]);
    app.get(format!("{}&after=--file", stream(&site)))
        .acting_as(&user)
        .await
        .assert_status(422);
    Ok(())
}

#[laravel::test]
async fn a_late_page_reads_what_it_missed_and_joins_the_shared_command(app: Application) -> laravel::Result<()> {
    let (remote, user, _, site) = site(&app, quick(), "0.15.0").await?;
    let url = stream(&site);
    let late = format!("{url}&after=s%3Da%3Bi%3D5");
    let (_, response, ()) = tokio::join!(
        app.get(&url).acting_as(&user),
        async {
            remote.wait_for(1).await;
            remote.writes(0, 8..=9);
            remote.says(0, "following");
            app.get(&late).acting_as(&user).await
        },
        async {
            remote.wait_for(2).await;
            remote.writes(1, 6..=9);
            remote.says(1, "following");
            until("the short read ends", || !remote.is_followed(1)).await;
            remote.writes(0, 10..=10);
        }
    );
    assert!(remote.script(1).ends_with("follow 's=a;i=5'"));
    let events = events(&response);
    assert_eq!(lines(&events), ["line 6", "line 7", "line 8", "line 9", "line 10"]);
    assert_eq!(remote.started(), 2);
    Ok(())
}

#[laravel::test]
async fn a_new_page_gets_older_lines_also_when_the_command_began_at_someone_elses_place(
    app: Application,
) -> laravel::Result<()> {
    let (remote, user, _, site) = site(&app, quick(), "0.15.0").await?;
    let lines_now = (1..=8).map(|n| OutputLine::stdout(entry(n, &format!("line {n}"))));
    remote.journal.lock().unwrap().extend(lines_now);
    let url = stream(&site);
    let back = format!("{url}&after=s%3Da%3Bi%3D5");
    let (_, response, ()) = tokio::join!(
        app.get(&back).acting_as(&user),
        async {
            remote.wait_for(1).await;
            remote.writes(0, 6..=7);
            remote.says(0, "following");
            app.get(&url).acting_as(&user).await
        },
        async {
            until("the read", || remote.reads.load(Ordering::Relaxed) == 1).await;
            // The read had it already.
            remote.writes(0, 8..=9);
        }
    );
    let events = events(&response);
    let expected: Vec<String> = (1..=9).map(|n| format!("line {n}")).collect();
    assert_eq!(lines(&events), expected);
    // On a busy machine the page can be told first that the log is opening.
    let live = events.iter().find(|event| event.data["state"] == "live").unwrap();
    assert_eq!(live.data["partial"], false);
    assert_eq!(remote.started(), 1);
    Ok(())
}

#[laravel::test]
async fn a_server_that_sends_more_older_lines_than_asked_adds_none(app: Application) -> laravel::Result<()> {
    let (remote, user, _, site) = site(&app, quick(), "0.15.0").await?;
    let too_many = (1..=300).map(|n| OutputLine::stdout(entry(n, &format!("line {n}"))));
    remote.journal.lock().unwrap().extend(too_many);
    let url = stream(&site);
    let back = format!("{url}&after=s%3Da%3Bi%3D298");
    let (_, response, ()) = tokio::join!(
        app.get(&back).acting_as(&user),
        async {
            remote.wait_for(1).await;
            remote.writes(0, 299..=300);
            remote.says(0, "following");
            app.get(&url).acting_as(&user).await
        },
        until("the read", || remote.reads.load(Ordering::Relaxed) == 1)
    );
    assert_eq!(lines(&events(&response)), ["line 299", "line 300"]);
    Ok(())
}

#[laravel::test]
async fn a_slow_page_is_told_how_many_lines_it_missed(app: Application) -> laravel::Result<()> {
    let settings = Settings {
        fresh: Settings::default().fresh,
        ..quick()
    };
    let (remote, user, _, site) = site(&app, settings, "0.15.0").await?;
    let (response, ()) = tokio::join!(app.get(stream(&site)).acting_as(&user), async {
        remote.wait_for(1).await;
        remote.says(0, "following");
        remote.writes(0, 1..=1);
        sleep(Duration::from_millis(50)).await;
        remote.writes(0, 2..=4001);
    });
    let events = events(&response);
    let lines = lines(&events);
    let skipped: u64 = events.iter().filter_map(|event| event.data["skipped"].as_u64()).sum();
    assert!(skipped > 0);
    assert_eq!(lines.len() as u64 + skipped, 4001);
    assert_eq!(lines.last().unwrap(), "line 4001");
    let largest = events
        .iter()
        .filter_map(|event| event.data["lines"].as_array())
        .map(Vec::len)
        .max();
    assert!(largest <= Some(500));
    Ok(())
}

#[laravel::test]
async fn a_secret_never_leaves_the_panel_also_not_in_two_pieces(app: Application) -> laravel::Result<()> {
    let (remote, user, _, mut site) = site(&app, quick(), "0.15.0").await?;
    let (response, changed) = tokio::join!(app.get(stream(&site)).acting_as(&user), async {
        remote.wait_for(1).await;
        remote.says(0, entry(1, "whole abcdef-123456"));
        remote.says(0, "following");
        remote.says(0, entry(2, "first abcdef"));
        sleep(Duration::from_millis(50)).await;
        remote.says(0, entry(3, "-123456 second"));
        sleep(Duration::from_millis(200)).await;
        // A secret that is new while someone watches.
        update!(site {
            environment: "TOKEN=brand-new-key"
        })
        .await?;
        remote.says(0, entry(4, "now brand-new-key"));
        Ok::<_, laravel::Error>(())
    });
    changed?;
    assert_eq!(
        lines(&events(&response)),
        [
            "whole [redacted]",
            "first [redacted]",
            "[redacted] second",
            "now [redacted]"
        ]
    );
    Ok(())
}

#[laravel::test]
async fn someone_who_lost_access_gets_no_more_lines(app: Application) -> laravel::Result<()> {
    let (remote, mut user, _, site) = site(&app, quick(), "0.15.0").await?;
    let reader = user.clone();
    let (response, changed) = tokio::join!(app.get(stream(&site)).acting_as(&reader), async {
        remote.wait_for(1).await;
        remote.says(0, "following");
        remote.writes(0, 1..=1);
        sleep(Duration::from_millis(200)).await;
        let other = Team::factory().create().await?;
        update!(user {
            current_team_id: other.id
        })
        .await?;
        sleep(Duration::from_millis(150)).await;
        remote.writes(0, 2..=2);
        Ok::<_, laravel::Error>(())
    });
    changed?;
    let events = events(&response);
    assert_eq!(lines(&events), ["line 1"]);
    assert_eq!(end(&events), "access");

    app.get(stream(&site)).acting_as(&user).await.assert_forbidden();
    app.get(stream(&site)).await.assert_unauthorized();
    Ok(())
}

#[laravel::test]
async fn a_removed_site_ends_the_stream(app: Application) -> laravel::Result<()> {
    let (remote, user, _, site) = site(&app, quick(), "0.15.0").await?;
    let url = stream(&site);
    let (response, removed) = tokio::join!(app.get(&url).acting_as(&user), async {
        remote.wait_for(1).await;
        remote.says(0, "following");
        site.delete().await
    });
    removed?;
    assert_eq!(end(&events(&response)), "removed");
    Ok(())
}

fn with_stored_sessions() -> Application {
    app::testing::configure()
        .with_env("SESSION_DRIVER", "database")
        .create()
}

#[laravel::test(app = with_stored_sessions)]
async fn signing_out_ends_the_open_stream(app: Application) -> laravel::Result<()> {
    let settings = Settings {
        longest_stream: Duration::from_secs(20),
        ..quick()
    };
    let (remote, user, _, site) = site(&app, settings, "0.15.0").await?;
    let signed_in = app
        .post("/login")
        .json(json!({"email": user.email, "password": "password"}))
        .await;
    signed_in.assert_authenticated_as(&user);
    let url = stream(&site);
    let (response, ()) = tokio::join!(app.get(&url).with_cookies_from(&signed_in), async {
        remote.wait_for(1).await;
        remote.says(0, "following");
        remote.writes(0, 1..=1);
        sleep(Duration::from_millis(400)).await;
        assert!(remote.is_followed(0), "a signed-in reader goes on");
        app.post("/logout")
            .with_cookies_from(&signed_in)
            .await
            .assert_redirect();
    });
    let events = events(&response);
    assert_eq!(lines(&events), ["line 1"]);
    assert_eq!(end(&events), "access");
    Ok(())
}

#[laravel::test]
async fn too_many_logs_or_streams_get_a_reason_instead_of_an_error(app: Application) -> laravel::Result<()> {
    let settings = Settings {
        logs: 1,
        per_person: 2,
        longest_stream: Duration::from_secs(20),
        ..quick()
    };
    let (remote, user, team, first) = site(&app, settings, "0.15.0").await?;
    let (second, _) = support::site_with_releases(&team, 1).await?;
    let url = stream(&first);
    let watch = || app.get(&url).acting_as(&user);
    // Starting at a cursor makes the second reader ask for older lines once it has a seat.
    laravel::task::select! {
        _ = watch().header("last-event-id", "s=a;i=1") => panic!("the first stream ended early"),
        _ = async {
            remote.wait_for(1).await;
            remote.says(0, "following");
            let other_log = app.get(stream(&second)).acting_as(&user).await;
            assert_eq!(end(&events(&other_log)), "limit-logs");
            watch().await
        } => panic!("the second stream ended early"),
        () = async {
            until("the second reader asks for older lines", || remote.reads.load(Ordering::Relaxed) > 0).await;
            let third = watch().await;
            assert_eq!(end(&events(&third)), "limit-person");
        } => {}
    }
    assert_eq!(remote.started(), 1);
    Ok(())
}

#[laravel::test]
async fn a_server_that_does_not_answer_is_tried_again(app: Application) -> laravel::Result<()> {
    let settings = Settings {
        longest_stream: Duration::from_secs(4),
        ..quick()
    };
    let (remote, user, _, site) = site(&app, settings, "0.15.0").await?;
    *remote.down.lock().unwrap() = true;
    let (response, ()) = tokio::join!(app.get(stream(&site)).acting_as(&user), async {
        remote.wait_for(2).await;
        *remote.down.lock().unwrap() = false;
        until("it answers", || {
            remote
                .follows
                .lock()
                .unwrap()
                .iter()
                .any(|follow| follow.exit.is_some())
        })
        .await;
        let answered = remote.started() - 1;
        remote.says(answered, "not-found");
        remote.says(answered, "following");
        sleep(Duration::from_millis(100)).await;
        remote.writes(answered, 1..=1);
    });
    let events = events(&response);
    assert_eq!(states(&events), ["opening", "silent", "missing", "live"]);
    assert_eq!(lines(&events), ["line 1"]);
    Ok(())
}

#[laravel::test]
async fn an_older_agent_is_never_asked_to_follow(app: Application) -> laravel::Result<()> {
    let (remote, user, _, site) = site(&app, quick(), "0.14.0").await?;
    assert_eq!(end(&events(&app.get(stream(&site)).acting_as(&user).await)), "agent");
    assert_eq!(remote.started(), 0);

    // The page then reads the log as before.
    let page = format!("/sites/{}", site.public_id);
    let shown = app.get(&page).acting_as(&user).await;
    shown.assert_inertia().equals("live_logs", false);
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        agent_version: Some("0.15.0")
    })
    .await?;
    let shown = app.get(&page).acting_as(&user).await;
    shown.assert_inertia().equals("live_logs", true);
    Ok(())
}

#[laravel::test]
async fn a_probe_says_whether_the_stream_would_open(app: Application) -> laravel::Result<()> {
    let (remote, user, _, site) = site(&app, quick(), "0.15.0").await?;
    let probe = format!("{}&probe=1", stream(&site));
    app.get(&probe).acting_as(&user).await.assert_no_content();
    app.get(&probe).await.assert_unauthorized();
    app.get(format!("/sites/{}/logs/stream?source=other", site.public_id))
        .acting_as(&user)
        .await
        .assert_status(422);
    assert_eq!(remote.started(), 0);
    Ok(())
}

async fn set_role(user: &User, team: &Team, role: TeamRole) -> laravel::Result<()> {
    user.teams().detach(team.id).await?;
    user.teams().attach((team.id, joined!(Membership { role }))).await?;
    Ok(())
}

/// The server of [`site`], who manages it, and the address of one of its own logs.
async fn server_log(
    app: &Application,
    settings: Settings,
    agent: &str,
    source: &str,
) -> laravel::Result<(FakeServer, User, Site, String)> {
    let (remote, viewer, team, site) = site(app, settings, agent).await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    update!(server {
        host_key: "ssh-ed25519 AAAAexample"
    })
    .await?;
    set_role(&viewer, &team, TeamRole::Admin).await?;
    let user = viewer;
    let url = format!("/servers/{}/logs/stream?source={source}", server.public_id);
    Ok((remote, user, site, url))
}

#[laravel::test]
async fn a_servers_own_log_is_followed_by_the_same_rules(app: Application) -> laravel::Result<()> {
    let (remote, user, _, url) = server_log(&app, quick(), "0.15.0", "system").await?;
    let written = |n: u32, program: &str, priority: &str, message: &str| {
        let mut entry: serde_json::Value = serde_json::from_str(&entry(n, message)).unwrap();
        entry["SYSLOG_IDENTIFIER"] = program.into();
        entry["PRIORITY"] = priority.into();
        entry.to_string()
    };
    let watch = || app.get(&url).acting_as(&user);
    let (one, two, ()) = tokio::join!(watch(), watch(), async {
        remote.wait_for(1).await;
        remote.says(0, written(1, "kernel", "3", "Out of memory: Killed process 71 (shop)"));
        remote.says(0, "following");
        // A program of the server can print what a site sends it, also in two pieces.
        remote.says(0, written(2, "proxy", "4", "sent abcdef"));
        remote.says(0, written(3, "proxy", "6", "-123456 on"));
        sleep(Duration::from_millis(300)).await;
        remote.ends(0, 255);
        remote.wait_for(2).await;
        remote.says(1, "following");
    });
    for response in [one, two] {
        let events = events(&response);
        assert_eq!(
            lines(&events),
            [
                "kernel: Out of memory: Killed process 71 (shop)",
                "proxy: sent [redacted]",
                "proxy: [redacted] on"
            ]
        );
        let levels = events
            .iter()
            .flat_map(|event| event.data["lines"].as_array().cloned().unwrap_or_default())
            .map(|line| line["level"].clone());
        assert_eq!(levels.collect::<Vec<_>>(), [json!("err"), json!("warn"), json!(null)]);
        assert!(states(&events).ends_with(&["silent".into(), "live".into()]));
    }
    assert_eq!(remote.script(0), format!("{HELPER} log system 200 follow"));
    assert_eq!(remote.script(1), format!("{HELPER} log system 200 follow 's=a;i=3'"));
    Ok(())
}

#[laravel::test]
async fn a_servers_log_and_the_log_of_its_site_are_two_logs(app: Application) -> laravel::Result<()> {
    let (remote, user, site, url) = server_log(&app, quick(), "0.15.0", "web-server").await?;
    let (server, of_site, ()) = tokio::join!(
        app.get(&url).acting_as(&user),
        app.get(stream(&site)).acting_as(&user),
        async {
            remote.wait_for(2).await;
            for follow in 0..2 {
                remote.says(follow, "not-found");
                remote.says(follow, "following");
            }
        }
    );
    for response in [server, of_site] {
        assert_eq!(states(&events(&response)).last().unwrap(), "missing");
    }
    let mut scripts = [remote.script(0), remote.script(1)];
    scripts.sort();
    assert_eq!(
        scripts,
        [
            format!("{HELPER} journal {} web 200 follow", site.id),
            format!("{HELPER} log web-server 200 follow"),
        ]
    );
    Ok(())
}

#[laravel::test]
async fn a_servers_log_ends_with_the_right_to_manage_it(app: Application) -> laravel::Result<()> {
    let settings = Settings {
        longest_stream: Duration::from_secs(20),
        ..quick()
    };
    let (remote, user, _, url) = server_log(&app, settings, "0.15.0", "agent").await?;
    let (response, changed) = tokio::join!(app.get(&url).acting_as(&user), async {
        remote.wait_for(1).await;
        remote.says(0, "following");
        let team = Team::find_or_fail(user.current_team_id).await?;
        set_role(&user, &team, TeamRole::Deployer).await
    });
    changed?;
    assert_eq!(end(&events(&response)), "access");
    app.get(&url).acting_as(&user).await.assert_forbidden();
    Ok(())
}

#[laravel::test]
async fn an_agent_without_server_logs_is_never_asked_for_one(app: Application) -> laravel::Result<()> {
    let (remote, user, _, url) = server_log(&app, quick(), "0.14.0", "system").await?;
    let events = events(&app.get(&url).acting_as(&user).await);
    assert_eq!(end(&events), "agent");
    assert_eq!(remote.started(), 0);
    Ok(())
}
