//! The app key as a file for the owner: a database that somebody restores by hand cannot be read without it.

use crate::support;
use crate::support::SignsIn as _;

use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use app::models::{AuditLog, Membership, Runtime, SetupStatus, Site, SiteStatus, TeamRole, User};
use laravel::model::{joined, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use tracing::field::{Field, Visit};
use tracing::instrument::WithSubscriber as _;
use tracing::span;

const KEY: &str = "base64:bWFkZS11cC1rZXktb2YtYS1zaG9wLW1hZGUtdXAtMDE=";
const OLDER: &str = "base64:b2xkZXItbWFkZS11cC1rZXktb2YtYS1zaG9wLTAwMDE=";
const OLDEST: &str = "base64:b2xkZXN0LW1hZGUtdXAta2V5LW9mLWEtc2hvcC0wMDE=";

fn path(site: &Site) -> String {
    format!("/sites/{}/app-key/file", site.public_id)
}

async fn shop(environment: &str) -> laravel::Result<(User, app::models::Team, Site)> {
    let (owner, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        domain: "shop.example.com",
        environment: environment,
    })
    .await?;
    Ok((owner, team, site))
}

async fn download(app: &Application, user: &User, site: &Site) -> TestResponse {
    app.post(path(site)).signed_in_as(user).json(json!({})).await
}

/// The file, as the browser saves it.
async fn file(app: &Application, user: &User, site: &Site) -> String {
    let response = download(app, user, site).await;
    response.assert_ok().assert_header("cache-control", "no-store");
    let body = response.json();
    assert_eq!(body["name"], "shop.example.com-app-key.txt");
    body["content"].as_str().unwrap().to_owned()
}

/// What an app reads from the file.
fn lines(file: &str) -> Vec<&str> {
    file.lines().filter(|line| !line.starts_with('#')).collect()
}

async fn diary() -> laravel::Result<Vec<AuditLog>> {
    AuditLog::query()
        .filter(AuditLog::action.eq("site.app_key.download"))
        .get()
        .await
}

#[laravel::test]
async fn the_owner_gets_the_app_key_with_the_older_ones(app: Application) -> laravel::Result<()> {
    let environment =
        format!("APP_NAME=Shop\nAPP_KEY={KEY}\nAPP_PREVIOUS_KEYS={OLDER},{OLDEST}\nDB_PASSWORD=hunter2\n");
    let (owner, team, site) = shop(&environment).await?;
    let file = file(&app, &owner, &site).await;
    assert_eq!(
        lines(&file),
        [format!("APP_KEY={KEY}"), format!("APP_PREVIOUS_KEYS={OLDER},{OLDEST}")]
    );
    let day = laravel::now().format("%Y-%m-%d").to_string();
    // A line that is only in shared/.env goes away when Sokmo writes that file the next time.
    for said in [
        "shop.example.com",
        day.as_str(),
        "under Environment",
        "shared/.env",
        "restored",
    ] {
        assert!(file.contains(said), "{said}");
    }

    let entries = diary().await?;
    assert_eq!(entries.len(), 1);
    assert_eq!(
        (
            entries[0].actor_name.as_str(),
            entries[0].target.as_str(),
            entries[0].team_id
        ),
        (owner.name.as_str(), "shop.example.com", team.id)
    );
    let keys = [KEY, OLDER, OLDEST];
    let all = json!(AuditLog::query().get().await?).to_string();
    assert!(keys.iter().all(|key| !all.contains(key)), "a key is in the Diary");
    support::assert_page_hides(&app, &owner, "/audit", &keys).await;
    let page = support::assert_page_hides(&app, &owner, "/", &keys).await;
    assert!(
        page.json()
            .to_string()
            .contains("downloaded the app key of shop.example.com.")
    );
    for tab in ["", "/backups", "/environment"] {
        support::assert_page_hides(&app, &owner, &format!("/sites/{}{tab}", site.public_id), &keys).await;
    }
    Ok(())
}

#[laravel::test]
async fn only_the_owner_gets_it_and_only_after_a_confirmation(app: Application) -> laravel::Result<()> {
    let (owner, team, site) = shop(&format!("APP_KEY={KEY}\n")).await?;
    let refused = |response: &TestResponse, status: u16| {
        response.assert_status(status);
        assert!(!response.text().contains(KEY));
    };
    refused(&app.post(path(&site)).json(json!({})).await, 401);
    let unconfirmed = app.post(path(&site)).acting_as(&owner).json(json!({})).await;
    refused(&unconfirmed, 423);
    for role in [TeamRole::Admin, TeamRole::Deployer, TeamRole::Viewer] {
        let member = User::factory().recycle(&team).with_role(role).create().await?;
        refused(&download(&app, &member, &site).await, 403);
        app.get(format!("/sites/{}/backups", site.public_id))
            .acting_as(&member)
            .await
            .assert_inertia()
            .equals("backups.can_download_key", false);
    }
    let (stranger, other) = support::owner().await?;
    refused(&download(&app, &stranger, &site).await, 404);
    // The owner of this team, but at work in another one.
    let mut away = User::find_or_fail(owner.id).await?;
    let role = TeamRole::Owner;
    away.teams().attach((&other, joined!(Membership { role }))).await?;
    update!(away {
        current_team_id: other.id
    })
    .await?;
    refused(&download(&app, &away, &site).await, 404);
    assert!(diary().await?.is_empty());
    Ok(())
}

/// The page and the file say which key it is.
#[laravel::test]
async fn it_says_when_the_server_may_have_another_key(app: Application) -> laravel::Result<()> {
    let (owner, _, mut site) = shop(&format!("APP_KEY={KEY}\n")).await?;
    let tab = format!("/sites/{}/backups", site.public_id);
    let state = async |expected: &str| {
        app.get(&tab)
            .acting_as(&owner)
            .await
            .assert_inertia()
            .equals("backups.app_key", expected);
    };
    state("saved").await;
    let sure = file(&app, &owner, &site).await;
    assert!(
        !sure.contains("may still have") && !sure.contains("on the server"),
        "{sure}"
    );

    update!(site {
        app_key_kept_at: laravel::now()
    })
    .await?;
    state("kept").await;
    let kept = file(&app, &owner, &site).await;
    assert_eq!(lines(&kept), [format!("APP_KEY={KEY}")]);
    assert!(kept.contains("This is the key that was on the server"));

    update!(site {
        app_key_kept_at: None::<Timestamp>,
        setup_status: SetupStatus::Failed,
        environment_changes: vec!["APP_KEY".to_owned()],
    })
    .await?;
    state("changing").await;
    let changing = file(&app, &owner, &site).await;
    assert_eq!(lines(&changing), [format!("APP_KEY={KEY}")]);
    assert!(changing.contains("The server may still have the old ones"));

    // A deploy that was cut off: nobody knows which release is live, and the app can still run.
    update!(site {
        setup_status: SetupStatus::Ok,
        environment_error: "Could not connect to the server.",
        current_release_id: None::<u64>,
        status: SiteStatus::Down,
    })
    .await?;
    state("changing").await;
    assert!(
        file(&app, &owner, &site)
            .await
            .contains("The server may still have the old ones")
    );

    // Written, and not restarted.
    update!(site {
        environment_error: None::<String>
    })
    .await?;
    state("waiting").await;
    let waiting = file(&app, &owner, &site).await;
    assert_eq!(lines(&waiting), [format!("APP_KEY={KEY}")]);
    assert!(waiting.contains("Until the app restarts, it may still use the old ones"));

    // An app that never ran has encrypted nothing with another key.
    update!(site {
        status: SiteStatus::Waiting
    })
    .await?;
    state("saved").await;
    Ok(())
}

/// The app reads its data with these too, so a change of one that is not there yet counts like a new key.
#[laravel::test]
async fn it_says_when_the_older_keys_or_the_cipher_may_be_others(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake();
    for changed in ["APP_PREVIOUS_KEYS", "APP_CIPHER"] {
        let environment = format!("APP_KEY={KEY}\nAPP_PREVIOUS_KEYS={OLDER}\nAPP_CIPHER=aes-256-gcm\n");
        let (owner, _, site) = shop(&environment).await?;
        let state = async |expected: &str| {
            app.get(format!("/sites/{}/backups", site.public_id))
                .acting_as(&owner)
                .await
                .assert_inertia()
                .equals("backups.app_key", expected);
        };
        state("saved").await;
        app.post(format!("/sites/{}/environment", site.public_id))
            .signed_in_as(&owner)
            .json(json!({"key": changed, "remove": true, "restart": false}))
            .await
            .assert_redirect();
        for (remote, place, said) in [
            (
                support::FakeRemote::new().refusing("no route to host"),
                "changing",
                "The server may still have the old ones",
            ),
            (
                support::FakeRemote::new(),
                "waiting",
                "Until the app restarts, it may still use the old ones",
            ),
        ] {
            remote.install(&app);
            app.job(support::environment_job(&site).await?).await.assert_succeeded();
            state(place).await;
            let file = file(&app, &owner, &site).await;
            assert!(
                file.contains(said) && !file.contains(&format!("{changed}=")),
                "{changed}"
            );
            // Again, for the server that answers.
            app.post(format!("/sites/{}/environment", site.public_id))
                .signed_in_as(&owner)
                .json(json!({"key": "APP_NAME", "value": place, "restart": false}))
                .await
                .assert_redirect();
        }
    }
    Ok(())
}

/// A key of another length than the usual one works only with its cipher.
#[laravel::test]
async fn the_cipher_goes_along_when_the_environment_names_one(app: Application) -> laravel::Result<()> {
    let (owner, _, site) = shop("APP_KEY=a1b2c3d4e5f6a7b8\nAPP_CIPHER=aes-128-cbc\n").await?;
    assert_eq!(
        lines(&file(&app, &owner, &site).await),
        ["APP_KEY=a1b2c3d4e5f6a7b8", "APP_CIPHER=aes-128-cbc"]
    );
    let (owner, _, site) = shop(&format!("APP_KEY={KEY}\nCIPHER=aes-128-cbc\nAPP_CIPHER=$CIPHER\n")).await?;
    let missing = file(&app, &owner, &site).await;
    assert_eq!(lines(&missing), [format!("APP_KEY={KEY}")]);
    assert!(missing.contains("APP_CIPHER is not in this file"));
    Ok(())
}

#[laravel::test]
async fn there_is_no_file_without_a_key_that_works(app: Application) -> laravel::Result<()> {
    for environment in [
        "APP_NAME=Shop\n",
        "APP_KEY=\n",
        "APP_KEY=\"${SHOP_KEY}\"\nSHOP_KEY=a1\n",
    ] {
        let (owner, _, site) = shop(environment).await?;
        download(&app, &owner, &site)
            .await
            .assert_status(422)
            .assert_invalid(&["app_key"]);
    }
    assert!(diary().await?.is_empty());

    // The key helps also without the older ones, and the file says that they are missing.
    let environment = format!("APP_KEY={KEY}\nAPP_PREVIOUS_KEYS=\"${{OLD_KEY}}\"\nOLD_KEY={OLDER}\n");
    let (owner, _, site) = shop(&environment).await?;
    let missing = file(&app, &owner, &site).await;
    assert_eq!(lines(&missing), [format!("APP_KEY={KEY}")]);
    assert!(missing.contains("APP_PREVIOUS_KEYS is not in this file"));
    let (owner, _, site) = shop(&format!("APP_KEY={KEY}\nAPP_PREVIOUS_KEYS=\n")).await?;
    assert!(!file(&app, &owner, &site).await.contains("PREVIOUS"));
    Ok(())
}

/// The same for every kind of app, and with a key that needs quotes.
#[laravel::test]
async fn the_line_is_the_one_that_the_app_reads(app: Application) -> laravel::Result<()> {
    for runtime in [Runtime::Php, Runtime::Rust, Runtime::Go] {
        for (environment, line) in [
            (
                "APP_KEY='with # and space'\nAPP_KEY=\"with # and space\"\n",
                "APP_KEY=\"with # and space\"",
            ),
            (" export\t APP_KEY\t= a1\n", "APP_KEY=a1"),
            ("APP_KEY=a1 # costs $NOTHING\n", "APP_KEY=a1 # costs $NOTHING"),
            ("APP_KEY='a$1'\n", "APP_KEY='a$1'"),
            ("APP_KEY=\"a\\$b\"\n", "APP_KEY=\"a\\$b\""),
        ] {
            let (owner, _, mut site) = shop(environment).await?;
            update!(site { runtime: runtime }).await?;
            let file = file(&app, &owner, &site).await;
            assert_eq!(lines(&file), [line], "{environment}");
        }
        // One kind of app takes the first line and another the last, so Sokmo does not guess.
        for (first, sign, second) in [(KEY, "", OLDER), (KEY, "export\t", OLDER), ("", "", KEY)] {
            let (owner, _, mut site) = shop(&format!("{sign}APP_KEY={first}\nAPP_KEY={second}\n")).await?;
            update!(site { runtime: runtime }).await?;
            let refused = download(&app, &owner, &site).await;
            refused.assert_status(422).assert_invalid(&["app_key"]);
            assert!(refused.text().contains("twice"), "{}", refused.text());
            // The page says so before somebody tries, and why without the key.
            let tab = format!("/sites/{}/backups", site.public_id);
            let page = support::assert_page_hides(&app, &owner, &tab, &[KEY, OLDER]).await;
            assert_eq!(page.json()["props"]["backups"]["app_key"], "unclear");
        }
    }
    Ok(())
}

/// Laravel for Rust and Go put a value in place of `$NAME`. Laravel for PHP does that only for `${NAME}`.
#[laravel::test]
async fn a_key_behind_a_bare_name_is_not_in_the_file(app: Application) -> laravel::Result<()> {
    for runtime in [Runtime::Php, Runtime::Rust, Runtime::Go] {
        let (owner, _, mut site) = shop(&format!("SHOPKEY={KEY}\nAPP_KEY=$SHOPKEY\n")).await?;
        update!(site { runtime: runtime }).await?;
        if runtime == Runtime::Php {
            assert_eq!(lines(&file(&app, &owner, &site).await), ["APP_KEY=$SHOPKEY"]);
        } else {
            let refused = download(&app, &owner, &site).await;
            refused.assert_status(422).assert_invalid(&["app_key"]);
        }
        let environment = format!("SHOPKEY={OLDER}\nAPP_KEY={KEY}\nAPP_PREVIOUS_KEYS=\"{OLDEST},$SHOPKEY\"\n");
        let (owner, _, mut site) = shop(&environment).await?;
        update!(site { runtime: runtime }).await?;
        let missing = file(&app, &owner, &site)
            .await
            .contains("APP_PREVIOUS_KEYS is not in this file");
        assert_eq!(missing, runtime != Runtime::Php);
    }
    Ok(())
}

#[laravel::test]
async fn no_older_key_is_left_out_in_silence(app: Application) -> laravel::Result<()> {
    // Laravel takes any 32 letters for a key.
    let dashes = "-".repeat(32);
    let (owner, _, site) = shop(&format!("APP_KEY={KEY}\nAPP_PREVIOUS_KEYS={dashes}\n")).await?;
    assert_eq!(
        lines(&file(&app, &owner, &site).await),
        [format!("APP_KEY={KEY}"), format!("APP_PREVIOUS_KEYS={dashes}")]
    );
    let environment = format!("APP_KEY={KEY}\nAPP_PREVIOUS_KEYS={OLDER}\nAPP_PREVIOUS_KEYS={OLDEST}\n");
    let (owner, _, site) = shop(&environment).await?;
    let missing = file(&app, &owner, &site).await;
    assert_eq!(lines(&missing), [format!("APP_KEY={KEY}")]);
    assert!(missing.contains("APP_PREVIOUS_KEYS is not in this file"));
    Ok(())
}

/// The panel has the environment until the site is gone, and nothing of it afterwards.
#[laravel::test]
async fn a_removed_site_has_no_key_any_more(app: Application) -> laravel::Result<()> {
    let (owner, _, mut site) = shop(&format!("APP_KEY={KEY}\n")).await?;
    update!(site {
        removing_at: laravel::now()
    })
    .await?;
    assert!(file(&app, &owner, &site).await.contains(KEY));
    let gone = path(&site);
    site.delete().await?;
    app.post(gone)
        .signed_in_as(&owner)
        .json(json!({}))
        .await
        .assert_status(404);
    Ok(())
}

/// Keeps the text of every log line of the requests that it follows.
#[derive(Clone, Default)]
struct Heard(Arc<Mutex<String>>);

impl Visit for Heard {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let _ = write!(self.0.lock().unwrap(), "{field}={value:?} ");
    }
}

impl tracing::Subscriber for Heard {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, span: &span::Attributes<'_>) -> span::Id {
        span.record(&mut self.clone());
        span::Id::from_u64(1)
    }
    fn record(&self, _: &span::Id, values: &span::Record<'_>) {
        values.record(&mut self.clone());
    }
    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        event.record(&mut self.clone());
    }
    fn enter(&self, _: &span::Id) {}
    fn exit(&self, _: &span::Id) {}
}

#[laravel::test]
async fn no_log_has_the_key(app: Application) -> laravel::Result<()> {
    let (owner, _, site) = shop(&format!("APP_KEY={KEY}\n")).await?;
    let (_, _, other) = shop("APP_NAME=Shop\n").await?;
    let heard = Heard::default();
    // With a single listener, a test beside this one can turn a line off for everybody: the first thread that comes
    // to it asks only its own listener. With two, it asks them all.
    let listener = tracing::Dispatch::new(heard.clone());
    let _second = tracing::Dispatch::new(Heard::default());
    file(&app, &owner, &site).with_subscriber(listener.clone()).await;
    // This one does write a line, so the test hears what a request logs.
    support::FakeRemote::new().refusing("no route to host").install(&app);
    let other_owner = User::query()
        .filter(User::current_team_id.eq(other.team_id))
        .first_or_fail()
        .await?;
    app.post(format!("/sites/{}/app-key", other.public_id))
        .signed_in_as(&other_owner)
        .json(json!({}))
        .into_future()
        .with_subscriber(listener.clone())
        .await
        .assert_status(422);
    let heard = heard.0.lock().unwrap();
    assert!(heard.contains("could not read the app key"));
    assert!(!heard.contains(KEY), "a key is in the log");
    Ok(())
}
