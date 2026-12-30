//! A release that closes a security problem: which marks the panel believes, whom they concern, and who hears of
//! it. Each test signs with a key of its own.

use crate::support;

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};

use app::actions::panel_updates;
use app::models::{Membership, PanelRelease, Team, TeamRole, User};
use app::notifications::{Channel, ChannelKind, ChannelSecrets, Delivery, EventType};
use app::services::release_signature::{ReleaseKey, SecurityFix};
use laravel::cache;
use laravel::db::Json;
use laravel::http::client::{self, HttpFake};
use laravel::model::{create, joined, update};
use laravel::testing::prelude::*;
use laravel::time::civil::Time;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};

const LIST: &str = "api.github.com/repos/sokmo-io/sokmo/releases*";
const HOLE: &str = "Anyone could read the log of a deploy.";
const OTHER_HOLE: &str = "A viewer could restart a server.";

/// A signing key that exists for one test.
struct Signer(tempfile::TempDir);

impl Signer {
    fn new() -> Self {
        // Short, because gpg keeps a socket there.
        let home = tempfile::Builder::new().prefix("sokmo").tempdir_in("/tmp").unwrap();
        std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let signer = Self(home);
        let person = "Release Test <release@example.invalid>";
        let make = ["--passphrase", "", "--quick-gen-key", person, "ed25519", "sign", "1d"];
        signer.gpg(&make, b"");
        signer
    }

    fn gpg(&self, arguments: &[&str], input: &[u8]) -> Vec<u8> {
        let mut child = Command::new("gpg")
            .args(["--batch", "--quiet", "--pinentry-mode", "loopback", "--homedir"])
            .arg(self.0.path())
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let done = child.wait_with_output().unwrap();
        assert!(done.status.success());
        done.stdout
    }

    fn key(&self) -> ReleaseKey {
        let armor = String::from_utf8(self.gpg(&["--armor", "--export"], b"")).unwrap();
        ReleaseKey::from_armor(&armor).unwrap()
    }

    fn sign(&self, text: &str) -> Vec<u8> {
        self.gpg(&["--detach-sign"], text.as_bytes())
    }
}

impl Drop for Signer {
    fn drop(&mut self) {
        let _ = Command::new("gpgconf")
            .arg("--homedir")
            .arg(self.0.path())
            .args(["--kill", "gpg-agent"])
            .status();
    }
}

/// The checksums of a release, with the marks that the release workflow writes for these lines.
fn sums(version: &str, lines: &[String]) -> String {
    let mut list = tempfile::NamedTempFile::new().unwrap();
    list.write_all(lines.join("\n").as_bytes()).unwrap();
    let marks = Command::new("bash")
        .args(["scripts/security-releases.sh", "marks", version])
        .arg(list.path())
        .output()
        .unwrap();
    assert!(marks.status.success(), "{}", String::from_utf8_lossy(&marks.stderr));
    let marks = String::from_utf8(marks.stdout).unwrap();
    format!(
        "# Sokmo {version}\n{}  sokmo-linux-x86_64.tar.gz\n{marks}",
        "0".repeat(64)
    )
}

fn line(version: &str, since: &str, about: &str) -> String {
    format!("{version} since {since}: {about}")
}

fn listed(versions: &[&str]) -> Value {
    let releases = versions.iter().map(|version| {
        json!({
            "tag_name": version, "draft": false, "prerelease": false, "published_at": "2026-12-20T08:00:00Z",
            "body": "# Security v99.1.0 since v0.0.1: Only words in the notes.",
        })
    });
    releases.collect()
}

/// GitHub with one release and its two signed files.
fn github(version: &str, sums: String, signature: Vec<u8>) -> HttpFake {
    client::fake()
        .with(LIST, listed(&[version]))
        .with(&file(version, "SHA256SUMS"), sums)
        .with(&file(version, "SHA256SUMS.sig"), client::response().body(signature))
        .with("hooks.slack.com/*", "ok")
}

fn file(version: &str, name: &str) -> String {
    format!("github.com/sokmo-io/sokmo/releases/download/{version}/{name}")
}

async fn slack(team: &Team) -> laravel::Result<Channel> {
    let secrets = ChannelSecrets::Slack {
        url: "https://hooks.slack.com/services/T0/B0/ops".into(),
    };
    create!(Channel {
        team_id: team.id,
        kind: ChannelKind::Slack,
        name: "ops",
        target: "hooks.slack.com/…",
        secrets,
        events: vec![EventType::PanelSecurity],
    })
    .await
}

async fn messages() -> laravel::Result<Vec<Delivery>> {
    Delivery::query().order_by(Delivery::id).get().await
}

/// What the owner's pages say: the urgent notice, and whether the signature was checked.
async fn shown(app: &Application, owner: &User) -> (Value, Value) {
    let page = app.get("/settings/about").acting_as(owner).await;
    let page = page.assert_inertia();
    let prop = |path: &str| page.prop(path).cloned().unwrap_or(Value::Null);
    (prop("panel_release.security"), prop("updates.release.signed"))
}

/// What the page says after "Check now".
async fn said_by_a_look(app: &Application, owner: &User) -> Value {
    let done = app.post("/settings/about/checks").acting_as(owner).await;
    let page = app.get("/settings/about").acting_as(owner).with_cookies_from(&done);
    json!(page.await.assert_inertia().page().flash)
}

/// A signed release of GitHub was looked at.
async fn looked(signer: &Signer, version: &str, lines: &[String]) -> laravel::Result<()> {
    let sums = sums(version, lines);
    let signature = signer.sign(&sums);
    let _http = github(version, sums, signature);
    panel_updates::check_daily().await
}

#[laravel::test]
async fn a_signed_mark_is_urgent_until_the_update_is_there(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let channel = slack(&team).await?;
    let signer = Signer::new();
    app.swap(signer.key());
    let sums = sums("v99.1.0", &[line("v99.1.0", "v0.1.0", HOLE)]);
    let signature = signer.sign(&sums);
    let http = github("v99.1.0", sums, signature);

    panel_updates::check_daily().await?;
    assert_eq!(
        shown(&app, &owner).await,
        (
            json!({ "problems": [HOLE], "closed_by": "v99.1.0", "gone": false, "later": false, "looks": true }),
            json!(true)
        )
    );
    let sent = messages().await?;
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (sent[0].channel_id, sent[0].event.known().unwrap()),
        (channel.id, EventType::PanelSecurity)
    );
    let message = serde_json::to_string(&sent[0].message)?;
    for part in [
        "v99.1.0",
        HOLE,
        "https://sokmo.io/install.sh | sudo bash",
        "/settings/about",
    ] {
        assert!(message.contains(part), "{part}: {message}");
    }

    // Neither the message nor the two files come again.
    panel_updates::check_daily().await?;
    assert_eq!(messages().await?.len(), 1);
    let files = http
        .sent()
        .iter()
        .filter(|sent| sent.url().contains("/download/"))
        .count();
    assert_eq!(files, 2);

    // The update is there: what runs is newer than the fix. A candidate comes before its own release, so the
    // running version itself would not do here.
    let mut known = PanelRelease::current().await?;
    let running = panel_updates::running_version();
    let closed = SecurityFix {
        version: "v0.0.2".parse()?,
        since: "v0.0.1".parse()?,
        about: HOLE.to_owned(),
    };
    update!(known {
        version: Some(&running),
        security_fixes: Json(vec![closed]),
    })
    .await?;
    let page = app.get("/settings/about").acting_as(&owner).await;
    page.assert_inertia().equals("panel_release", Value::Null);
    Ok(())
}

#[laravel::test]
async fn a_release_without_a_mark_looks_as_before(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    slack(&team).await?;
    let signer = Signer::new();
    app.swap(signer.key());
    let sums = sums("v99.1.0", &[]);
    let signature = signer.sign(&sums);
    let _http = github("v99.1.0", sums, signature);
    panel_updates::check_daily().await?;
    assert_eq!(shown(&app, &owner).await, (Value::Null, json!(true)));
    assert!(messages().await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn a_mark_that_the_signature_does_not_cover_is_not_believed(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    slack(&team).await?;
    let signer = Signer::new();
    app.swap(signer.key());
    let marked = sums("v99.1.0", &[line("v99.1.0", "v0.1.0", HOLE)]);
    let plain = signer.sign(&sums("v99.1.0", &[]));
    let stranger = Signer::new().sign(&marked);
    let older = sums("v99.0.0", &[line("v99.0.0", "v0.1.0", HOLE)]);
    let of_older = signer.sign(&older);
    for (what, sums, signature) in [
        ("a line added later", marked.clone(), plain),
        ("another key", marked.clone(), stranger),
        ("no signature", marked, Vec::new()),
        ("the file of an older release", older, of_older),
    ] {
        let _http = github("v99.1.0", sums, signature);
        panel_updates::check_daily().await?;
        assert_eq!(shown(&app, &owner).await, (Value::Null, json!(false)), "{what}");
        // The release itself is not hidden.
        let known = PanelRelease::current().await?;
        assert_eq!(known.version.as_deref(), Some("v99.1.0"), "{what}");
        assert_eq!(known.check_error, None, "{what}");
        assert!(messages().await?.is_empty(), "{what}");
    }

    // Without the files too, and the next look tries again.
    {
        let _http = client::fake()
            .with(LIST, listed(&["v99.1.0"]))
            .with("github.com/*", 404);
        panel_updates::check_daily().await?;
        assert_eq!(shown(&app, &owner).await, (Value::Null, json!(false)));
    }
    let sums = sums("v99.1.0", &[line("v99.1.0", "v0.1.0", HOLE)]);
    let signature = signer.sign(&sums);
    let _http = github("v99.1.0", sums, signature);
    panel_updates::check_daily().await?;
    assert_eq!(shown(&app, &owner).await.1, json!(true));
    assert_eq!(messages().await?.len(), 1);
    Ok(())
}

#[laravel::test]
async fn a_panel_that_skips_versions_hears_of_every_fix_once(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    slack(&team).await?;
    let signer = Signer::new();
    app.swap(signer.key());
    // The newest release itself closes nothing.
    let mut lines = vec![line("v98.0.1", "v0.1.0", HOLE), line("v98.2.0", "v0.0.1", OTHER_HOLE)];
    let first = sums("v99.0.0", &lines);
    {
        let signature = signer.sign(&first);
        let _http = github("v99.0.0", first, signature);
        panel_updates::check_daily().await?;
    }
    assert_eq!(shown(&app, &owner).await.0["problems"], json!([OTHER_HOLE, HOLE]));
    let sent = messages().await?;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].title, "Update Sokmo: v99.0.0 fixes 2 security problems");

    // A normal release later says nothing new, and one with another fix does.
    for (version, more, count) in [("v99.1.0", false, 1), ("v99.2.0", true, 2)] {
        if more {
            lines.push(line(version, "v0.1.0", "A guest could open a closed page."));
        }
        let next = sums(version, &lines);
        let signature = signer.sign(&next);
        let _http = github(version, next, signature);
        panel_updates::check_daily().await?;
        assert_eq!(messages().await?.len(), count, "{version}");
    }
    Ok(())
}

#[laravel::test]
async fn a_panel_that_never_had_the_problem_stays_quiet(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    slack(&team).await?;
    let signer = Signer::new();
    app.swap(signer.key());
    // One began after the version that runs, one was closed before it.
    let sums = sums(
        "v99.1.0",
        &[line("v99.1.0", "v98.0.0", HOLE), line("v0.0.9", "v0.0.1", OTHER_HOLE)],
    );
    let signature = signer.sign(&sums);
    let _http = github("v99.1.0", sums, signature);
    panel_updates::check_daily().await?;
    assert_eq!(shown(&app, &owner).await, (Value::Null, json!(true)));
    assert!(messages().await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn the_message_does_not_wait_for_the_end_of_quiet_hours(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let mut channel = slack(&team).await?;
    update!(channel {
        quiet_from: Some(Time::constant(22, 0, 0, 0)),
        quiet_until: Some(Time::constant(7, 0, 0, 0)),
    })
    .await?;
    let night: Timestamp = "2026-12-26T23:00:00Z".parse()?;
    assert!(channel.holds(EventType::DeployFailed, night));
    assert!(!channel.holds(EventType::PanelSecurity, night));
    // The owner of the channel can hold back everything.
    update!(channel { quiet_holds_down: true }).await?;
    assert!(channel.holds(EventType::PanelSecurity, night));
    Ok(())
}

#[laravel::test]
async fn a_dismissal_lasts_a_day_and_only_for_one_owner(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let mut second = User::factory().create().await?;
    second
        .teams()
        .attach((&team, joined!(Membership { role: TeamRole::Owner })))
        .await?;
    update!(second {
        current_team_id: team.id
    })
    .await?;
    let signer = Signer::new();
    app.swap(signer.key());
    let sums = sums("v99.1.0", &[line("v99.1.0", "v0.1.0", HOLE)]);
    let signature = signer.sign(&sums);
    let _http = github("v99.1.0", sums, signature);
    panel_updates::check_daily().await?;

    app.post("/settings/about/dismissals")
        .acting_as(&owner)
        .json(json!({ "version": "v99.1.0" }))
        .await
        .assert_redirect();
    assert_eq!(shown(&app, &owner).await.0["later"], json!(true));
    assert_eq!(shown(&app, &second).await.0["later"], json!(false));
    app.travel(25.hours());
    assert_eq!(shown(&app, &owner).await.0["later"], json!(false));
    Ok(())
}

#[laravel::test]
async fn a_deleted_release_keeps_its_warning_but_is_not_offered(app: Application) -> laravel::Result<()> {
    let (owner, _) = support::owner().await?;
    let signer = Signer::new();
    app.swap(signer.key());
    looked(&signer, "v99.1.0", &[line("v99.1.0", "v0.1.0", HOLE)]).await?;
    for (left, offered) in [(vec![], None), (vec!["v98.0.0"], Some("v98.0.0"))] {
        let _http = client::fake().with(LIST, listed(&left)).with("github.com/*", 404);
        panel_updates::check_daily().await?;
        assert_eq!(PanelRelease::current().await?.version.as_deref(), offered);
        let security = shown(&app, &owner).await.0;
        assert_eq!(
            (&security["problems"], &security["closed_by"], &security["gone"]),
            (&json!([HOLE]), &json!("v99.1.0"), &json!(true))
        );
        let page = app.get("/settings/about").acting_as(&owner).await;
        let page = page.assert_inertia();
        page.equals("updates.security.gone", true);
        let release = page.prop("updates.release").cloned().unwrap_or(Value::Null);
        assert_eq!(release["version"].as_str(), offered);
        // It is no news that there is nothing newer.
        assert_eq!(said_by_a_look(&app, &owner).await, json!({}));
    }

    // An older release that has the fix too is a way out.
    let lines = [line("v98.0.0", "v0.1.0", HOLE)];
    looked(&signer, "v99.2.0", &lines).await?;
    let _http = client::fake()
        .with(LIST, listed(&["v98.0.0"]))
        .with("github.com/*", 404);
    panel_updates::check_daily().await?;
    let security = shown(&app, &owner).await.0;
    assert_eq!(
        (&security["closed_by"], &security["gone"]),
        (&json!("v98.0.0"), &json!(false))
    );
    Ok(())
}

#[laravel::test]
async fn only_a_checked_version_is_said_to_close_a_problem(app: Application) -> laravel::Result<()> {
    let (owner, _) = support::owner().await?;
    let signer = Signer::new();
    app.swap(signer.key());
    looked(&signer, "v99.1.0", &[line("v99.1.0", "v0.1.0", HOLE)]).await?;
    let _http = client::fake()
        .with(LIST, listed(&["v99.2.0"]))
        .with("github.com/*", 404);
    panel_updates::check_daily().await?;
    let page = app.get("/settings/about").acting_as(&owner).await;
    page.assert_inertia()
        .equals("panel_release.version", "v99.2.0")
        .equals("panel_release.security.closed_by", "v99.1.0")
        .equals("panel_release.security.gone", false)
        .equals("updates.release.version", "v99.2.0")
        .equals("updates.release.signed", false)
        .equals("updates.security.closed_by", "v99.1.0");
    Ok(())
}

#[laravel::test]
async fn two_looks_do_not_run_at_once(app: Application) -> laravel::Result<()> {
    let (owner, _) = support::owner().await?;
    let http = client::fake().with(LIST, listed(&[]));
    let other = cache::lock("panel-release:look", 5.minutes())?;
    assert!(other.acquire().await?);
    panel_updates::check_daily().await?;
    assert_eq!(
        said_by_a_look(&app, &owner).await,
        json!({ "info": "Sokmo is looking for a new version already. Reload the page in a moment." })
    );
    http.assert_sent_count(0);
    other.release().await?;
    panel_updates::check_daily().await?;
    http.assert_sent_count(1);
    Ok(())
}

#[laravel::test]
async fn a_message_names_what_is_new_and_counts_the_rest(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    slack(&team).await?;
    let signer = Signer::new();
    app.swap(signer.key());
    // The second line begins too late by mistake, so this panel does not know that it has the problem.
    let mut lines = vec![line("v99.1.0", "v0.1.0", HOLE), line("v99.1.0", "v98.0.0", OTHER_HOLE)];
    looked(&signer, "v99.1.0", &lines).await?;
    lines[1] = line("v99.1.0", "v0.1.0", OTHER_HOLE);
    looked(&signer, "v99.2.0", &lines).await?;
    let sent = messages().await?;
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].title, "Update Sokmo: v99.2.0 fixes a security problem");
    assert_eq!(
        serde_json::to_value(&sent[1].message)?["text"],
        "A viewer could restart a server. Your panel has this problem, and 1 that you were told about before. Press \
         Update now in the panel, or run the command on its server. Your sites keep running during the update."
    );
    Ok(())
}

#[laravel::test]
async fn a_long_list_of_problems_leaves_room_for_the_command(app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    slack(&team).await?;
    let signer = Signer::new();
    app.swap(signer.key());
    let lines: Vec<String> = (1..=21)
        .map(|number| line("v99.1.0", "v0.1.0", &format!("Problem {number} {}.", "x".repeat(185))))
        .collect();
    let http = {
        let sums = sums("v99.1.0", &lines);
        let signature = signer.sign(&sums);
        github("v99.1.0", sums, signature)
    };
    panel_updates::check_daily().await?;
    let text = serde_json::to_value(&messages().await?[0].message)?["text"].to_string();
    assert!(text.contains("Problem 3 ") && !text.contains("Problem 4 "), "{text}");
    assert!(text.contains(" And 18 more."), "{text}");
    drop(http);
    Ok(())
}

#[laravel::test]
async fn the_release_step_refuses_what_a_panel_would_not_read(_app: Application) {
    let fits = |bytes: usize| {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(&vec![b'a'; bytes]).unwrap();
        let done = Command::new("bash")
            .args(["scripts/security-releases.sh", "fits"])
            .arg(file.path())
            .output()
            .unwrap();
        done.status.success()
    };
    assert!(fits(panel_updates::MAX_SIGNED_BYTES));
    assert!(!fits(panel_updates::MAX_SIGNED_BYTES + 1));
}

#[laravel::test]
async fn an_unchanged_list_is_not_sent_again(app: Application) -> laravel::Result<()> {
    let signer = Signer::new();
    app.swap(signer.key());
    let sums = sums("v99.1.0", &[]);
    let signature = signer.sign(&sums);
    let http = client::fake()
        .with(LIST, |request: &client::Request| {
            if request.has_header("if-none-match", "\"one\"") {
                client::response().status(304)
            } else {
                client::response().header("etag", "\"one\"").json(listed(&["v99.1.0"]))
            }
        })
        .with(&file("v99.1.0", "SHA256SUMS"), sums)
        .with(&file("v99.1.0", "SHA256SUMS.sig"), client::response().body(signature));
    panel_updates::check_daily().await?;
    http.assert_sent_count(3);
    app.travel(3.hours());
    panel_updates::check_daily().await?;
    http.assert_sent_count(4);
    assert!(http.sent()[3].has_header("if-none-match", "\"one\""));
    let known = PanelRelease::current().await?;
    assert_eq!(known.version.as_deref(), Some("v99.1.0"));
    assert!(known.checked_at.is_some_and(|at| at.plus(1.hour()).is_future()));
    Ok(())
}

#[laravel::test]
async fn an_unchanged_first_page_says_nothing_about_the_second(_app: Application) -> laravel::Result<()> {
    let agents: Vec<String> = (1..=100).map(|number| format!("agent-v0.{number}.0")).collect();
    let agents: Vec<&str> = agents.iter().map(String::as_str).collect();
    let github = |second: Value| {
        let first = listed(&agents);
        client::fake().with(LIST, move |request: &client::Request| {
            if request.has_header("if-none-match", "\"one\"") {
                client::response().status(304)
            } else if request.url().ends_with("page=1") {
                client::response().header("etag", "\"one\"").json(first.clone())
            } else {
                client::response().json(second.clone())
            }
        })
    };
    for (second, offered) in [(listed(&["v99.1.0"]), Some("v99.1.0")), (listed(&[]), None)] {
        let _http = github(second);
        panel_updates::check_daily().await?;
        assert_eq!(PanelRelease::current().await?.version.as_deref(), offered);
    }
    Ok(())
}

#[laravel::test]
async fn panels_look_every_three_hours_at_different_minutes() {
    let times: Vec<String> = (0..50)
        .map(|panel| panel_updates::looks_at(&format!("https://panel-{panel}.example.com")))
        .collect();
    let mut different = times.clone();
    different.sort();
    different.dedup();
    assert!(different.len() > 30, "{times:?}");
    assert_eq!(times[0], panel_updates::looks_at("https://panel-0.example.com"));
    for time in times {
        let fields: Vec<&str> = time.split(' ').collect();
        let [minute, hours, "*", "*", "*"] = fields[..] else {
            panic!("{time}");
        };
        assert!(minute.parse::<u8>().unwrap() < 60, "{time}");
        assert!(["0-23/3", "1-23/3", "2-23/3"].contains(&hours), "{time}");
    }
}
