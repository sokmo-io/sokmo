//! The Storage page: connecting a bucket, testing it against a local S3 server, and attaching it
//! to a site.

use crate::support;
use crate::support::SignsIn as _;
use crate::support::backups::World;

use std::net::IpAddr;
use std::time::Duration;

use crate::support::s3::{ACCESS_KEY, BUCKET, FakeS3, Mode, REGION, SECRET_KEY, connection, local_storage};
use app::jobs::PushEnvironment;
use app::models::{
    AuditLog, Backup, BackupDefault, BackupEvery, BackupKind, BackupPlan, BackupStatus, BackupTrigger, PanelCopy,
    SetupStatus, Site, StorageConnection, StorageKeys, Team, TeamRole, User,
};
use app::services::object_storage::{self, Place};
use app::services::public_http::Resolver;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

const PAGE: &str = "/storage";

fn form(endpoint: &str) -> serde_json::Value {
    json!({
        "name": "Backups",
        "endpoint": endpoint,
        "region": REGION,
        "bucket": BUCKET,
        "prefix": "/shop/files/",
        "access_key": ACCESS_KEY,
        "secret_key": SECRET_KEY,
    })
}

async fn saved(team: &Team) -> laravel::Result<StorageConnection> {
    StorageConnection::first_where(StorageConnection::team_id.eq(team.id))
        .await?
        .or_abort(404)
}

async fn diary() -> laravel::Result<Vec<(String, String)>> {
    let entries = AuditLog::query().order_by(AuditLog::id).get().await?;
    let text = json!(entries).to_string();
    for secret in [ACCESS_KEY, SECRET_KEY] {
        assert!(!text.contains(secret), "a key reached the Diary");
    }
    Ok(entries.into_iter().map(|entry| (entry.action, entry.result)).collect())
}

fn entries(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected
        .iter()
        .map(|(action, result)| ((*action).to_owned(), (*result).to_owned()))
        .collect()
}

#[laravel::test(app = local_storage)]
async fn a_new_connection_is_encrypted_tested_and_left_clean(app: Application) -> laravel::Result<()> {
    let s3 = FakeS3::start();
    let (owner, team) = support::owner().await?;
    app.post(PAGE)
        .acting_as(&owner)
        .json(form(&s3.endpoint))
        .await
        .assert_redirect_to(PAGE);

    let seen = s3.seen();
    let path = seen[0].strip_prefix("PUT ").unwrap();
    assert!(
        path.starts_with("/acme-files/shop/files/sokmo/connection-test-"),
        "{path}"
    );
    assert_eq!(
        seen[..3],
        [format!("PUT {path}"), format!("GET {path}"), format!("DELETE {path}")]
    );
    // Then an upload in parts, as a backup needs it.
    let of_upload: Vec<_> = seen[3..].iter().map(|line| line.split('?').next().unwrap()).collect();
    assert_eq!(
        of_upload,
        [
            format!("POST {path}"),
            "GET /acme-files".to_owned(),
            format!("GET {path}"),
            format!("DELETE {path}")
        ]
    );
    assert!(s3.is_empty());

    let connection = saved(&team).await?;
    assert_eq!(connection.prefix.as_deref(), Some("shop/files"));
    assert!(connection.tested_at.is_some() && connection.test_error.is_none());
    assert_eq!(connection.keys.secret_key, SECRET_KEY);
    let stored: String = laravel::db::table("storage_connections")
        .value("keys")
        .await?
        .unwrap_or_default();
    assert!(!stored.is_empty() && !stored.contains(ACCESS_KEY) && !stored.contains(SECRET_KEY));

    support::assert_page_hides(&app, &owner, PAGE, &[ACCESS_KEY, SECRET_KEY, "TESTACCESSKEY"])
        .await
        .assert_inertia()
        .component("Storage/Index")
        .equals("can_manage", true)
        .first("connections", |row| {
            row.equals("id", connection.public_id.to_string())
                .equals("key_hint", "…WXYZ")
                .equals("prefix", "shop/files")
                .equals("test_error", serde_json::Value::Null)
                .missing("keys")
                .etc()
        });
    assert_eq!(
        diary().await?,
        entries(&[("storage.create", "succeeded"), ("storage.test", "succeeded")])
    );
    app.get("/audit")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .first("entries", |row| {
            row.equals("action", "storage.test")
                .equals("target", "Backups")
                .equals("target_url", PAGE)
                .etc()
        });
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_failed_test_says_what_to_fix_without_the_services_own_text(app: Application) -> laravel::Result<()> {
    let s3 = FakeS3::start();
    let (owner, team) = support::owner().await?;
    let connection = connection(&team, &s3.endpoint).await?;
    let path = format!("{PAGE}/{}/test", connection.public_id);
    for (mode, expected) in [
        (
            Mode::Refuses("PUT", 403, "InvalidAccessKeyId"),
            "doesn't know this access key",
        ),
        (
            Mode::Refuses("PUT", 403, "SignatureDoesNotMatch"),
            "secret key doesn't match",
        ),
        (Mode::Refuses("PUT", 404, "NoSuchBucket"), "no bucket named acme-files"),
        (Mode::Refuses("PUT", 403, "AccessDenied"), "may not write to acme-files"),
        (
            Mode::Refuses("GET", 403, "AccessDenied"),
            "may not read from acme-files",
        ),
        (Mode::Refuses("DELETE", 403, "AccessDenied"), "is still there"),
        (
            Mode::Refuses("PUT", 400, "AuthorizationHeaderMalformed"),
            "is not in eu-west-1",
        ),
        (Mode::Refuses("PUT", 503, "SlowDown"), "Try again in a few minutes"),
        (Mode::Refuses("PUT", 400, "SomethingNew"), "HTTP 400 (SomethingNew)"),
        (Mode::Floods, "not the one it wrote"),
        (Mode::Refuses("POST", 403, "AccessDenied"), "That needs PutObject"),
        (
            Mode::RefusesParts(403, "AccessDenied"),
            "That needs ListMultipartUploadParts",
        ),
        (
            Mode::RefusesUploads(403, "AccessDenied"),
            "That needs ListBucketMultipartUploads",
        ),
    ] {
        s3.set(mode);
        app.travel(1.minute());
        app.post(&path).acting_as(&owner).await.assert_redirect_to(PAGE);
        let error = saved(&team).await?.test_error.unwrap_or_default();
        assert!(error.contains(expected), "{error}");
        assert!(!error.contains(ACCESS_KEY), "{error}");
        if !matches!(mode, Mode::Refuses("DELETE", ..)) {
            assert!(s3.is_empty(), "left a file behind: {expected}");
        }
    }
    assert!(diary().await?.iter().all(|(_, result)| result == "failed"));

    s3.set(Mode::Works);
    app.travel(1.minute());
    app.post(&path).acting_as(&owner).await.assert_redirect_to(PAGE);
    assert_eq!(saved(&team).await?.test_error, None);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn redirects_are_not_followed_and_silence_ends_the_test(app: Application) -> laravel::Result<()> {
    let s3 = FakeS3::start();
    let elsewhere: &'static FakeS3 = Box::leak(Box::new(FakeS3::start()));
    let (owner, team) = support::owner().await?;
    let connection = connection(&team, &s3.endpoint).await?;
    let path = format!("{PAGE}/{}/test", connection.public_id);

    s3.set(Mode::Redirects(&elsewhere.endpoint));
    app.post(&path).acting_as(&owner).await.assert_redirect_to(PAGE);
    assert!(
        saved(&team)
            .await?
            .test_error
            .unwrap_or_default()
            .contains("is not in eu-west-1")
    );
    assert!(elsewhere.seen().is_empty());

    s3.set(Mode::Hangs);
    app.post(&path).acting_as(&owner).await.assert_redirect_to(PAGE);
    assert!(
        saved(&team)
            .await?
            .test_error
            .unwrap_or_default()
            .contains("took too long")
    );
    Ok(())
}

#[laravel::test]
async fn private_endpoints_are_refused_when_saved_and_after_the_name_resolves(app: Application) -> laravel::Result<()> {
    let http = client::fake().prevent_stray_requests();
    let (owner, team) = support::owner().await?;
    for endpoint in [
        "http://s3.example.com",
        "https://127.0.0.1:9000",
        "https://169.254.169.254",
        "https://[::1]",
        "https://10.0.0.5",
        "https://storage.internal",
        "https://localhost",
        "https://user:pass@s3.example.com",
        "https://s3.example.com/acme-files",
    ] {
        app.travel(1.minute());
        app.post(PAGE)
            .acting_as(&owner)
            .json(form(endpoint))
            .await
            .assert_status(422)
            .assert_invalid(&["endpoint"]);
    }
    app.assert_database_empty("storage_connections").await;

    for answers in [
        vec![IpAddr::from([10, 0, 0, 1])],
        vec![IpAddr::from([203, 0, 113, 8]), IpAddr::from([169, 254, 169, 254])],
    ] {
        app.swap(Resolver::fake(answers));
        app.travel(1.minute());
        app.post(PAGE)
            .acting_as(&owner)
            .json(form("https://s3.example.com"))
            .await
            .assert_status(422)
            .assert_invalid(&["endpoint"])
            .assert_see("private or local");
    }
    app.assert_database_empty("storage_connections").await;

    app.travel(1.minute());
    let mut anyway = form("https://s3.example.com");
    anyway["save_anyway"] = json!(true);
    app.post(PAGE)
        .acting_as(&owner)
        .json(anyway)
        .await
        .assert_redirect_to(PAGE);
    let reason = saved(&team).await?.test_error.unwrap_or_default();
    assert!(reason.contains("private or local"), "{reason}");
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn a_space_is_tested_at_the_private_address_that_a_droplet_gets(app: Application) -> laravel::Result<()> {
    app.swap(Resolver::fake(vec![IpAddr::from([10, 130, 255, 254])]));
    let http = client::fake()
        .prevent_stray_requests()
        .with("https://sgp1.digitaloceanspaces.com/*", 403);
    let (owner, _) = support::owner().await?;
    app.post(PAGE)
        .acting_as(&owner)
        .json(form("https://sgp1.digitaloceanspaces.com"))
        .await
        .assert_status(422)
        .assert_invalid(&["access_key", "test"])
        .assert_see("may not write to acme-files. In DigitalOcean")
        .assert_see("choose Read/Write/Delete for acme-files.")
        .assert_dont_see("PutObject");
    http.assert_sent_count(1);
    Ok(())
}

#[laravel::test]
async fn a_public_name_is_tested_at_its_checked_address(app: Application) -> laravel::Result<()> {
    app.swap(Resolver::fake(vec![IpAddr::from([203, 0, 113, 8])]));
    let http = client::fake()
        .prevent_stray_requests()
        .with("https://s3.example.com/*", 403);
    let (owner, _) = support::owner().await?;
    app.post(PAGE)
        .acting_as(&owner)
        .json(form("https://s3.example.com/"))
        .await
        .assert_status(422)
        .assert_invalid(&["access_key", "test"])
        .assert_see("may not write");
    http.assert_sent_count(1);
    let sent = http.sent();
    assert!(
        sent[0]
            .url()
            .starts_with("https://s3.example.com/acme-files/shop/files/sokmo/")
    );
    assert_eq!(StorageConnection::query().count().await?, 0);
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_new_connection_that_fails_is_not_saved_and_names_the_field(app: Application) -> laravel::Result<()> {
    let s3 = FakeS3::start();
    let (owner, team) = support::owner().await?;
    for (mode, field, reason) in [
        (
            Mode::Refuses("PUT", 403, "InvalidAccessKeyId"),
            Some("access_key"),
            "doesn't know this access key",
        ),
        (
            Mode::Refuses("PUT", 403, "SignatureDoesNotMatch"),
            Some("secret_key"),
            "secret key doesn't match",
        ),
        (
            Mode::Refuses("PUT", 404, "NoSuchBucket"),
            Some("bucket"),
            "no bucket named acme-files",
        ),
        (
            Mode::Refuses("PUT", 400, "AuthorizationHeaderMalformed"),
            Some("region"),
            "is not in eu-west-1",
        ),
        (Mode::Floods, Some("endpoint"), "not the one it wrote"),
        (
            Mode::Refuses("PUT", 503, "SlowDown"),
            None,
            "Try again in a few minutes",
        ),
    ] {
        s3.set(mode);
        app.travel(1.minute());
        let refused = app.post(PAGE).acting_as(&owner).json(form(&s3.endpoint)).await;
        refused.assert_status(422);
        let errors = refused.json()["errors"].clone();
        let named: Vec<&String> = errors
            .as_object()
            .unwrap()
            .keys()
            .filter(|key| *key != "test")
            .collect();
        assert_eq!(named, field.iter().collect::<Vec<_>>(), "{errors}");
        let text = errors[field.unwrap_or("test")].to_string();
        assert!(text.contains(reason), "{text}");
        assert!(!errors["test"].is_null(), "the form offers to save anyway");
        assert!(!errors.to_string().contains(ACCESS_KEY) && !errors.to_string().contains(SECRET_KEY));
    }
    assert_eq!(StorageConnection::query().count().await?, 0);
    assert!(diary().await?.is_empty());

    s3.set(Mode::Refuses("PUT", 404, "NoSuchBucket"));
    app.travel(1.minute());
    let mut anyway = form(&s3.endpoint);
    anyway["save_anyway"] = json!(true);
    app.post(PAGE)
        .acting_as(&owner)
        .json(anyway)
        .await
        .assert_redirect_to(PAGE);
    let kept = saved(&team).await?;
    assert!(kept.tested_at.is_some());
    assert!(kept.test_error.unwrap_or_default().contains("no bucket named"));
    assert_eq!(
        diary().await?,
        entries(&[("storage.create", "succeeded"), ("storage.test", "failed")])
    );
    Ok(())
}

#[laravel::test]
async fn a_failed_form_does_not_keep_the_keys_in_the_session(app: Application) -> laravel::Result<()> {
    let (owner, _) = support::owner().await?;
    app.post(PAGE)
        .acting_as(&owner)
        .from(PAGE)
        .form([
            ("name", "Backups"),
            ("endpoint", "http://s3.example.com"),
            ("region", REGION),
            ("bucket", "Not A Bucket"),
            ("access_key", ACCESS_KEY),
            ("secret_key", SECRET_KEY),
        ])
        .await
        .assert_redirect_to(PAGE)
        .assert_invalid(&["endpoint", "bucket"])
        .assert_session_has_input("name", "Backups")
        .assert_session_missing_input("access_key")
        .assert_session_missing_input("secret_key");
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn editing_keeps_the_secret_until_a_new_one_is_typed(app: Application) -> laravel::Result<()> {
    let s3 = FakeS3::start();
    let (owner, team) = support::owner().await?;
    let connection = connection(&team, &s3.endpoint).await?;
    let path = format!("{PAGE}/{}", connection.public_id);
    let mut tested = connection.clone();
    update!(tested {
        test_error: "An earlier reason."
    })
    .await?;
    let change = async |fields: serde_json::Value| -> TestResponse {
        let mut form = json!({
            "name": "Backups", "endpoint": s3.endpoint, "region": REGION, "bucket": BUCKET, "prefix": "shop",
        });
        form.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        app.travel(1.minute());
        app.put(&path).acting_as(&owner).json(form).await
    };

    change(json!({"name": "Files", "access_key": "", "secret_key": null}))
        .await
        .assert_redirect_to(PAGE);
    let renamed = saved(&team).await?;
    assert_eq!(renamed.name, "Files");
    assert_eq!(renamed.test_error.as_deref(), Some("An earlier reason."));
    assert!(
        renamed.tested_at.is_none() && s3.seen().is_empty(),
        "a new name needs no test"
    );

    change(json!({"prefix": ""})).await.assert_redirect_to(PAGE);
    let moved = saved(&team).await?;
    assert_eq!((moved.prefix.as_deref(), moved.test_error.as_deref()), (None, None));
    assert!(*moved.keys == *connection.keys && moved.tested_at.is_some());

    change(json!({"access_key": "ANOTHERACCESSKEY1234"}))
        .await
        .assert_status(422)
        .assert_invalid(&["secret_key"]);
    assert!(*saved(&team).await?.keys == *connection.keys);

    change(json!({"secret_key": "wrong-secret"}))
        .await
        .assert_status(422)
        .assert_invalid(&["secret_key", "test"]);
    assert!(*saved(&team).await?.keys == *connection.keys);
    change(json!({"secret_key": "wrong-secret", "save_anyway": true}))
        .await
        .assert_redirect_to(PAGE);
    let wrong = saved(&team).await?;
    assert_eq!(
        (&*wrong.keys.access_key, &*wrong.keys.secret_key),
        (ACCESS_KEY, "wrong-secret")
    );
    assert!(
        wrong
            .test_error
            .unwrap_or_default()
            .contains("secret key doesn't match")
    );

    assert!(diary().await?.iter().any(|(action, _)| action == "storage.update"));
    let logs = AuditLog::query().get().await?;
    assert!(!json!(logs).to_string().contains("wrong-secret"));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn a_result_for_changed_settings_is_dropped(_app: Application) -> laravel::Result<()> {
    let s3 = FakeS3::start();
    let (owner, team) = support::owner().await?;
    let tested = connection(&team, &s3.endpoint).await?;
    let mut changed = tested.clone();
    update!(changed { bucket: "other-files" }).await?;

    let result = app::actions::storage::test(&owner, &tested, &Resolver::default()).await?;
    assert!(result.is_none());
    assert!(saved(&team).await?.tested_at.is_none());
    assert!(diary().await?.is_empty());
    Ok(())
}

#[laravel::test]
async fn only_managers_of_the_team_change_connections(app: Application) -> laravel::Result<()> {
    let http = client::fake().prevent_stray_requests();
    let (_, team) = support::owner().await?;
    let (stranger, _) = support::owner().await?;
    let theirs = connection(&team, "https://s3.example.com").await?;
    let missing = laravel::str::uuid();

    let attempts = async |user: &User, id: String| -> Vec<u16> {
        app.travel(1.minute());
        let path = format!("{PAGE}/{id}");
        vec![
            app.put(&path)
                .acting_as(user)
                .json(form("https://s3.example.com"))
                .await
                .status()
                .as_u16(),
            app.post(format!("{path}/test")).acting_as(user).await.status().as_u16(),
            app.delete(&path).acting_as(user).await.status().as_u16(),
        ]
    };
    assert_eq!(attempts(&stranger, theirs.public_id.to_string()).await, [404; 3]);
    assert_eq!(attempts(&stranger, missing.to_string()).await, [404; 3]);

    for role in [TeamRole::Viewer, TeamRole::Deployer] {
        let member = User::factory().recycle(&team).with_role(role).create().await?;
        assert_eq!(member.current_team_id, team.id);
        assert_eq!(attempts(&member, theirs.public_id.to_string()).await, [403; 3]);
        app.post(PAGE)
            .acting_as(&member)
            .json(form("https://s3.example.com"))
            .await
            .assert_forbidden();
        app.get(PAGE)
            .acting_as(&member)
            .await
            .assert_inertia()
            .equals("can_manage", false)
            .has_count("connections", 1);
    }
    app.get(PAGE)
        .acting_as(&stranger)
        .await
        .assert_inertia()
        .has_count("connections", 0);
    app.get(PAGE).await.assert_redirect_to("/login");

    let kept = saved(&team).await?;
    assert_eq!((kept.name, kept.updated_at), (theirs.name, theirs.updated_at));
    http.assert_nothing_sent();
    assert!(diary().await?.is_empty());

    let admin = User::factory()
        .recycle(&team)
        .with_role(TeamRole::Admin)
        .create()
        .await?;
    app.delete(format!("{PAGE}/{}", theirs.public_id))
        .acting_as(&admin)
        .await
        .assert_redirect_to(PAGE);
    app.assert_database_empty("storage_connections").await;
    assert_eq!(diary().await?, entries(&[("storage.delete", "succeeded")]));
    Ok(())
}

#[laravel::test]
async fn attaching_writes_every_key_at_once_and_can_restart(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        setup_status: SetupStatus::Ok,
        environment: "APP_KEY=kept\nAWS_BUCKET=old\nAWS_PREFIX=old\n",
    })
    .await?;
    let mut connection = connection(&team, "https://s3.example.com").await?;
    let path = format!("/sites/{}/storage", site.public_id);
    let attach = async |restart: bool| {
        app.post(&path)
            .acting_as(&owner)
            .json(json!({"connection": connection.public_id, "restart": restart}))
            .await
    };

    attach(true).await.assert_redirect();
    queue.assert_pushed_times::<PushEnvironment>(1);
    let after = Site::find_or_fail(site.id).await?;
    assert!(after.environment_restart);
    assert_eq!(
        after.environment.as_deref().unwrap(),
        &format!(
            "APP_KEY=kept\nAWS_BUCKET=acme-files\nAWS_PREFIX=shop\nFILESYSTEM_DISK=s3\nAWS_ACCESS_KEY_ID={ACCESS_KEY}\n\
             AWS_SECRET_ACCESS_KEY={SECRET_KEY}\nAWS_DEFAULT_REGION=eu-west-1\nAWS_ENDPOINT=https://s3.example.com\n\
             AWS_USE_PATH_STYLE_ENDPOINT=true\n"
        )
    );
    assert!(
        !after
            .environment_config_keys
            .iter()
            .any(|key| key.contains("ACCESS_KEY"))
    );
    assert!(after.environment_config_keys.iter().any(|key| key == "AWS_BUCKET"));
    assert_eq!(
        diary().await?,
        entries(&[("env.update", "queued"), ("storage.attach", "succeeded")])
    );
    app.get("/audit")
        .acting_as(&owner)
        .await
        .assert_inertia()
        .first("entries", |row| {
            row.equals("action", "storage.attach")
                .equals("meta.site", site.domain.clone())
                .etc()
        });
    app.get("/").acting_as(&owner).await.assert_inertia().equals(
        "diary.0.text",
        format!("attached the storage connection Backups to {}.", site.domain),
    );
    app.get(PAGE)
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("connections.0.sites", json!([site.domain]));
    let page = format!("/sites/{}", site.public_id);
    support::assert_page_hides(&app, &owner, &page, &[ACCESS_KEY, SECRET_KEY]).await;
    support::assert_page_hides(&app, &owner, &format!("{page}/environment"), &[ACCESS_KEY, SECRET_KEY])
        .await
        .assert_inertia()
        .first("storage_connections", |row| {
            row.equals("name", "Backups")
                .equals("bucket", BUCKET)
                .missing("endpoint")
                .etc()
        });

    update!(connection { prefix: None::<String> }).await?;
    app.post(&path)
        .acting_as(&owner)
        .json(json!({"connection": connection.public_id}))
        .await
        .assert_redirect();
    let after = Site::find_or_fail(site.id).await?;
    assert!(!after.environment.as_deref().unwrap().contains("AWS_PREFIX") && !after.environment_restart);
    Ok(())
}

#[laravel::test]
async fn attaching_needs_a_manager_and_a_connection_of_the_same_team(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (owner, team) = support::owner().await?;
    let (other_owner, other_team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let ours = connection(&team, "https://s3.example.com").await?;
    let theirs = connection(&other_team, "https://s3.example.com").await?;
    let path = format!("/sites/{}/storage", site.public_id);
    let attach = async |user: &User, id: laravel::str::Uuid| -> TestResponse {
        app.post(&path).acting_as(user).json(json!({"connection": id})).await
    };

    for id in [theirs.public_id, laravel::str::uuid()] {
        attach(&owner, id)
            .await
            .assert_status(422)
            .assert_invalid_messages(&[("connection", "Choose one of this team's storage connections.")]);
    }
    attach(&other_owner, theirs.public_id).await.assert_not_found();
    let deployer = User::factory()
        .recycle(&team)
        .with_role(TeamRole::Deployer)
        .create()
        .await?;
    attach(&deployer, ours.public_id).await.assert_forbidden();
    let environment = format!("/sites/{}/environment", site.public_id);
    app.get(&environment)
        .acting_as(&deployer)
        .await
        .assert_inertia()
        .has_count("storage_connections", 0);
    app.get(&environment)
        .acting_as(&owner)
        .await
        .assert_inertia()
        .has("storage_connections.0");

    assert!(Site::find_or_fail(site.id).await?.environment.is_none());
    queue.assert_nothing_pushed();
    assert!(diary().await?.is_empty());
    Ok(())
}

fn own_keys() -> StorageKeys {
    StorageKeys {
        access_key: "UPLOADSACCESSKEY1234".into(),
        secret_key: "example".into(),
    }
}

const OWN_KEY: &str = "This key also reaches your backups. Connect a bucket with a key of its own for this site.";

#[laravel::test(app = local_storage)]
async fn storage_for_backups_is_not_given_to_a_site(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (app, mut site) = (&world.app, world.site.clone());
    update!(site {
        environment: "APP_KEY=kept\n"
    })
    .await?;
    // The same key, for a bucket that has no backups.
    let twin = connection(&world.team, "https://s3.example.com").await?;
    let mut other = connection(&world.team, "https://s3.example.com").await?;
    update!(other {
        name: "Uploads",
        bucket: "acme-uploads",
        keys: own_keys(),
    })
    .await?;
    let attach = async |id: laravel::str::Uuid| {
        app.post(format!("/sites/{}/storage", site.public_id))
            .acting_as(&world.owner)
            .json(json!({ "connection": id }))
            .await
    };
    let refused = async || {
        for id in [world.connection.public_id, twin.public_id] {
            attach(id)
                .await
                .assert_status(422)
                .assert_invalid_messages(&[("connection", OWN_KEY)]);
        }
        let environment = Site::find_or_fail(site.id).await?.environment;
        assert_eq!(environment.as_deref().map(String::as_str), Some("APP_KEY=kept\n"));
        Ok::<_, laravel::Error>(())
    };

    // It holds one.
    let mut backup = world.request().await?;
    refused().await?;
    app.get(format!("/sites/{}/environment", site.public_id))
        .acting_as(&world.owner)
        .await
        .assert_inertia()
        .equals("storage_connections.0.for_backups", true)
        .equals("storage_connections.1.for_backups", true)
        .equals("storage_connections.2.name", "Uploads")
        .equals("storage_connections.2.for_backups", false);
    update!(backup {
        status: BackupStatus::Failed
    })
    .await?;

    // A schedule sends them there.
    let mut plan = create!(BackupPlan {
        team_id: world.team.id,
        site_id: site.id,
        storage_connection_id: Some(world.connection.id),
        every: BackupEvery::Daily,
        keep_days: 14_i16,
        time_zone: "UTC",
    })
    .await?;
    refused().await?;
    update!(plan {
        every: BackupEvery::Off
    })
    .await?;

    // New sites get such a schedule.
    let default = create!(BackupDefault {
        team_id: world.team.id,
        storage_connection_id: Some(world.connection.id),
        every: BackupEvery::Daily,
        keep_days: 14_i16,
        time_zone: "UTC",
        chosen_by: "Ada",
    })
    .await?;
    refused().await?;
    attach(other.public_id).await.assert_redirect();
    default.delete().await?;

    // A schedule that is off and a backup that failed need nothing there.
    attach(world.connection.public_id).await.assert_redirect();
    let environment = Site::find_or_fail(site.id).await?.environment.unwrap();
    assert!(environment.contains(ACCESS_KEY));
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn backups_do_not_begin_in_storage_whose_key_a_site_has(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let (mut other, _) = support::site_with_releases(&world.team, 1).await?;
    update!(other {
        domain: "blog.example.com",
        // Typed by hand, for a program that has its own names.
        environment: format!("APP_KEY=kept\nUPLOADS_KEY=\"{ACCESS_KEY}\"\n"),
    })
    .await?;
    let schedule = async |keep_days: i16| {
        world
            .app
            .put("/backup-plans")
            .acting_as(&world.owner)
            .json(json!({
                "sites": [world.site.public_id], "every": "daily", "keep_days": keep_days,
                "storage": world.connection.public_id,
            }))
            .await
    };
    let now = async || {
        world
            .app
            .post(format!("/sites/{}/backups", world.site.public_id))
            .acting_as(&world.owner)
            .json(json!({ "storage": world.connection.public_id }))
            .await
    };
    let reason =
        "The key of Backups is in the .env of blog.example.com. Choose a bucket with a key of its own for backups.";
    for answer in [schedule(14).await, now().await] {
        answer
            .assert_status(422)
            .assert_invalid_messages(&[("storage", reason)]);
    }
    world.app.assert_database_empty("backup_plans").await;
    world.app.assert_database_empty("backups").await;
    let storage = async || world.app.get(PAGE).acting_as(&world.owner).await.assert_inertia();
    storage().await.has_count("connections.0.sites_with_key", 0);

    // A part of another value is not the key, and another team has its own.
    let (_, team) = support::owner().await?;
    let (mut theirs, _) = support::site_with_releases(&team, 1).await?;
    update!(theirs {
        environment: format!("AWS_ACCESS_KEY_ID={ACCESS_KEY}\n")
    })
    .await?;
    update!(other {
        environment: format!("NOTE=not-{ACCESS_KEY}\n")
    })
    .await?;
    schedule(14).await.assert_redirect();
    storage().await.has_count("connections.0.sites_with_key", 0);

    // Whoever has both already keeps the backups, and hears about it.
    update!(other {
        environment: format!("AWS_ACCESS_KEY_ID={ACCESS_KEY}\n")
    })
    .await?;
    schedule(30).await.assert_redirect();
    // The first copy of the schedule is on its way since it was turned on.
    update!(Backup::query() { status: BackupStatus::Failed }).await?;
    now().await.assert_redirect();
    storage()
        .await
        .equals("connections.0.sites_with_key", json!(["blog.example.com"]))
        // The key alone does not say that the site uses this bucket.
        .has_count("connections.0.sites", 0);
    support::assert_page_hides(&world.app, &world.owner, PAGE, &[ACCESS_KEY, SECRET_KEY]).await;
    Ok(())
}

/// A row of the Storage page says what its bucket holds.
#[laravel::test]
async fn a_bucket_says_what_it_holds(app: Application) -> laravel::Result<()> {
    app.freeze_second();
    let world = World::new(app).await?;
    let holds = async |user: &User| {
        let page = world.app.get(PAGE).acting_as(user).await.assert_inertia();
        page.page().props["connections"][0]["copies"].clone()
    };
    let nothing = json!({ "sites": 0, "bytes": 0, "newest": null, "panel": false });
    assert_eq!(holds(&world.owner).await, nothing);

    let now = laravel::now().timestamp();
    // The site had another main domain at the first copy.
    let site = Some(world.site.id);
    for (site_id, domain, bytes, status, age) in [
        (site, "old.example.com", 4_000, BackupStatus::Succeeded, 9),
        (site, "shop.example.com", 5_000, BackupStatus::Succeeded, 5),
        (None, "removed.example.com", 1_000, BackupStatus::Succeeded, 7),
        (site, "shop.example.com", 70_000, BackupStatus::Failed, 1),
        (site, "shop.example.com", 70_000, BackupStatus::Expired, 2),
    ] {
        create!(Backup {
            team_id: world.team.id,
            site_id,
            storage_connection_id: Some(world.connection.id),
            kind: BackupKind::Database,
            site_name: domain,
            domain: domain,
            database_name: "shop",
            actor: "The schedule",
            status,
            trigger: BackupTrigger::Schedule,
            public_key: "age1example",
            bytes: Some(bytes),
            started_at: Some(now.minus(age.hours())),
        })
        .await?;
    }
    create!(PanelCopy {
        storage_connection_id: Some(world.connection.id),
        trigger: BackupTrigger::Schedule,
        actor: "Sokmo",
        status: BackupStatus::Succeeded,
        release: "v0.2.0",
        bytes: Some(500),
        started_at: Some(now.minus(6.hours())),
    })
    .await?;
    let held = holds(&world.owner).await;
    assert_eq!(
        (&held["sites"], &held["bytes"], &held["panel"]),
        (&json!(2), &json!(10_500), &json!(true))
    );
    assert_eq!(held["newest"], json!(now.minus(5.hours())));

    // Another owner has a bucket of their own, and hears nothing of these.
    let (other, team) = support::owner().await?;
    connection(&team, "https://s3.example.com").await?;
    assert_eq!(holds(&other).await, nothing);
    Ok(())
}

/// Another key for the same bucket reaches the same backups.
#[laravel::test(app = local_storage)]
async fn one_bucket_under_two_keys_is_one_storage(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let mut backups = world.connection.clone();
    update!(backups {
        endpoint: "https://s3.example.com"
    })
    .await?;
    let mut twin = connection(&world.team, "https://s3.example.com").await?;
    update!(twin {
        name: "Twin",
        prefix: Some("uploads"),
        keys: own_keys(),
    })
    .await?;
    let attach = async || {
        world
            .app
            .post(format!("/sites/{}/storage", world.site.public_id))
            .acting_as(&world.owner)
            .json(json!({ "connection": twin.public_id }))
            .await
    };
    let start = async || {
        world
            .app
            .post(format!("/sites/{}/backups", world.site.public_id))
            .acting_as(&world.owner)
            .json(json!({ "storage": world.connection.public_id }))
            .await
    };

    // The site has the bucket, however its address is written.
    let mut site = world.site.clone();
    for environment in [
        "AWS_BUCKET=acme-files\nAWS_ENDPOINT=https://S3.example.com:443/\n",
        "UPLOADS_BUCKET=\"acme-files\"\nUPLOADS_ENDPOINT=s3.example.com\n",
        "AWS_BUCKET=acme-files\nAWS_ENDPOINT=https://acme-files.s3.example.com\n",
    ] {
        update!(site { environment }).await?;
        start().await.assert_status(422).assert_invalid_messages(&[(
            "storage",
            &format!(
                "{} uses the bucket of Backups. Choose a bucket of their own for backups.",
                site.domain
            ),
        )]);
    }
    // Laravel uses Amazon S3 itself when no address is set, whatever else stands there.
    update!(backups {
        endpoint: "https://s3.eu-west-1.amazonaws.com"
    })
    .await?;
    for environment in [
        "AWS_BUCKET=acme-files\nAWS_USE_PATH_STYLE_ENDPOINT=false\n",
        "AWS_BUCKET=acme-files\nAWS_ENDPOINT=\nAWS_USE_PATH_STYLE_ENDPOINT=true\n",
        "AWS_BUCKET=acme-files\nMEDIA_BUCKET=media\nMEDIA_ENDPOINT=https://storage.example.com\n",
    ] {
        update!(site { environment }).await?;
        start().await.assert_status(422).assert_invalid(&["storage"]);
    }
    update!(backups {
        endpoint: "https://s3.example.com"
    })
    .await?;
    // Another bucket there, and a name that only looks like it.
    for environment in [
        "AWS_BUCKET=acme-uploads\nDB_DATABASE=acme-files\nAWS_ENDPOINT=https://s3.example.com\n",
        "AWS_BUCKET=acme-files\nAWS_ENDPOINT=https://storage.example.com\n",
    ] {
        update!(site { environment }).await?;
        start().await.assert_redirect();
        update!(Backup::query() { status: BackupStatus::Failed }).await?;
    }

    start().await.assert_redirect();
    attach().await.assert_status(422).assert_invalid_messages(&[(
        "connection",
        "Your backups are in this bucket. Choose another bucket for this site.",
    )]);
    world
        .app
        .get(format!("/sites/{}/environment", world.site.public_id))
        .acting_as(&world.owner)
        .await
        .assert_inertia()
        .equals("storage_connections.1.name", "Twin")
        .equals("storage_connections.1.for_backups", true);

    // What a site has already goes on, and the page names it.
    update!(site {
        environment: "AWS_BUCKET=acme-files\nAWS_ENDPOINT=https://s3.example.com\n"
    })
    .await?;
    world
        .app
        .get(PAGE)
        .acting_as(&world.owner)
        .await
        .assert_inertia()
        .equals("connections.0.sites_with_key", json!([site.domain]));
    Ok(())
}

/// A second bucket with the key of the backups holds none of them.
#[laravel::test(app = local_storage)]
async fn a_site_is_named_only_beside_storage_that_holds_backups(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let mut uploads = connection(&world.team, &world.s3.endpoint).await?;
    update!(uploads {
        name: "Uploads",
        bucket: "acme-uploads"
    })
    .await?;
    world.request().await?;
    let mut site = world.site.clone();
    let own = own_keys().access_key;
    update!(site {
        environment: format!(
            "AWS_ACCESS_KEY_ID={own}\nAWS_BUCKET=acme-uploads\nAWS_ENDPOINT={}\n",
            world.s3.endpoint
        )
    })
    .await?;
    let page = world.app.get(PAGE).acting_as(&world.owner).await.assert_inertia();
    page.has_count("connections.0.sites_with_key", 0)
        .has_count("connections.1.sites_with_key", 0);
    Ok(())
}

/// A change by hand and a pasted `.env` follow the rule of "Use storage".
#[laravel::test(app = local_storage)]
async fn no_change_of_the_env_brings_the_storage_of_the_backups(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let world = World::ready(app).await?;
    let mut backups = world.connection.clone();
    update!(backups {
        endpoint: "https://s3.example.com"
    })
    .await?;
    world.request().await?;
    let mut site = support::backups::site(&world.team).await?;
    let kept = "APP_KEY=kept\nAWS_ENDPOINT=https://s3.example.com\n";
    update!(site { environment: kept }).await?;
    let url = format!("/sites/{}/environment", site.public_id);
    let set = async |key: &str, value: &str| {
        let body = json!({ "key": key, "value": value });
        world.app.post(&url).signed_in_as(&world.owner).json(body).await
    };
    let import = async |entries: serde_json::Value| {
        let url = format!("{url}/import");
        let body = json!({ "entries": entries });
        world.app.post(url).signed_in_as(&world.owner).json(body).await
    };
    let key = "AWS_ACCESS_KEY_ID has the key of your backups. Use a bucket with a key of its own for this site.";
    let bucket = "AWS_BUCKET is the bucket of your backups. Choose another bucket for this site.";
    let answers = [
        (set("AWS_ACCESS_KEY_ID", ACCESS_KEY).await, key),
        (set("AWS_BUCKET", BUCKET).await, bucket),
        (
            import(json!([{ "key": "APP_NAME", "value": "Shop" }, { "key": "AWS_BUCKET", "value": BUCKET }])).await,
            bucket,
        ),
    ];
    for (answer, reason) in answers {
        answer.assert_status(422).assert_invalid_messages(&[("key", reason)]);
    }
    let environment = Site::find_or_fail(site.id).await?.environment;
    assert_eq!(environment.as_deref().map(String::as_str), Some(kept));

    set("AWS_BUCKET", "acme-uploads").await.assert_redirect();
    // What a site has already stays, and it can move away.
    update!(site {
        environment: format!("{kept}AWS_BUCKET={BUCKET}\nAWS_ACCESS_KEY_ID={ACCESS_KEY}\n"),
        environment_pending_at: None::<laravel::time::Timestamp>,
    })
    .await?;
    set("APP_NAME", "Shop").await.assert_redirect();
    set("AWS_BUCKET", "acme-uploads").await.assert_redirect();
    Ok(())
}

/// Before the update, Sokmo did not keep what a change took out.
#[laravel::test(app = local_storage)]
async fn a_change_from_before_the_update_has_to_be_in_use_first(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let mut site = support::backups::site(&world.team).await?;
    let (_, releases) = support::site_with_releases(&world.team, 1).await?;
    update!(site {
        current_release_id: Some(releases[0].id),
        environment: "APP_KEY=kept\nAWS_BUCKET=acme-uploads\n",
        environment_id: Some(laravel::str::uuid()),
        environment_changes: vec!["AWS_BUCKET".to_owned()],
        environment_error: Some("ssh: timed out"),
    })
    .await?;
    let start = async || {
        world
            .app
            .post(format!("/sites/{}/backups", world.site.public_id))
            .acting_as(&world.owner)
            .json(json!({ "storage": world.connection.public_id }))
            .await
    };
    let unknown = format!(
        "Sokmo does not know which storage {} still uses: a change of its .env from before the last update of Sokmo is \
         not in use yet. Finish that on its Environment page, then try again.",
        site.domain
    );
    start()
        .await
        .assert_status(422)
        .assert_invalid_messages(&[("storage", &unknown)]);

    // Another change on top makes it no clearer. Once the app started with all of it, it is.
    let save = async |value: &str| {
        world
            .app
            .post(format!("/sites/{}/environment", site.public_id))
            .signed_in_as(&world.owner)
            .json(json!({ "key": "APP_NAME", "value": value, "restart": true }))
            .await
            .assert_redirect();
        support::environment_job(&site).await
    };
    support::backups::remote(&support::backups::server("0.15.0")).install(&world.app);
    let job = save("Shop").await?;
    start().await.assert_status(422);
    world.app.job(job).await.assert_succeeded();
    // A change that Sokmo saw from its start is known.
    save("Store").await?;
    start().await.assert_redirect();
    Ok(())
}

#[laravel::test(app = local_storage)]
async fn an_edit_brings_no_key_of_a_site_to_the_backups(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let mut connection = world.connection.clone();
    update!(connection { keys: own_keys() }).await?;
    let mut site = world.site.clone();
    update!(site {
        environment: format!("APP_KEY=kept\nAWS_ACCESS_KEY_ID={ACCESS_KEY}\n")
    })
    .await?;
    let edit = async |access: &str, secret: &str| {
        world
            .app
            .put(format!("{PAGE}/{}", connection.public_id))
            .acting_as(&world.owner)
            .json(json!({
                "name": "Backups", "endpoint": world.s3.endpoint, "region": REGION, "bucket": BUCKET,
                "prefix": "shop", "access_key": access, "secret_key": secret,
            }))
            .await
    };
    let plan = create!(BackupPlan {
        team_id: world.team.id,
        site_id: site.id,
        storage_connection_id: Some(connection.id),
        every: BackupEvery::Daily,
        keep_days: 14_i16,
        time_zone: "UTC",
    })
    .await?;
    edit(ACCESS_KEY, SECRET_KEY)
        .await
        .assert_status(422)
        .assert_invalid_messages(&[(
            "access_key",
            &format!(
                "This key is in the .env of {}. Use a key of its own for backups.",
                site.domain
            ),
        )]);
    assert!(*StorageConnection::find_or_fail(connection.id).await?.keys == own_keys());

    // Without backups it may have the key, and one that it has already stays.
    plan.delete().await?;
    edit(ACCESS_KEY, SECRET_KEY).await.assert_redirect();
    create!(BackupPlan {
        team_id: world.team.id,
        site_id: site.id,
        storage_connection_id: Some(connection.id),
        every: BackupEvery::Daily,
        keep_days: 14_i16,
        time_zone: "UTC",
    })
    .await?;
    edit("", SECRET_KEY).await.assert_redirect();
    Ok(())
}

/// Until the server has the new `.env`, the app still reaches the old bucket, and Sokmo says so.
#[laravel::test(app = local_storage)]
async fn the_key_that_a_server_still_has_counts(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let mut site = world.site.clone();
    let (_, releases) = support::site_with_releases(&world.team, 1).await?;
    update!(site {
        current_release_id: Some(releases[0].id),
        environment: format!("APP_KEY=kept\nAWS_ACCESS_KEY_ID={ACCESS_KEY}\n"),
    })
    .await?;
    let mut buckets = Vec::new();
    for (name, access_key) in [("Uploads", "UPLOADSACCESSKEY1234"), ("Media", "MEDIAACCESSKEY123456")] {
        let mut bucket = connection(&world.team, "https://storage.example.com").await?;
        update!(bucket {
            name,
            bucket: format!("acme-{}", name.to_lowercase()),
            keys: StorageKeys {
                access_key: access_key.into(),
                secret_key: "example".into(),
            },
        })
        .await?;
        buckets.push(bucket);
    }
    let attach = async |bucket: &StorageConnection| {
        world
            .app
            .post(format!("/sites/{}/storage", site.public_id))
            .acting_as(&world.owner)
            .json(json!({ "connection": bucket.public_id, "restart": true }))
            .await
            .assert_redirect();
        support::environment_job(&site).await
    };
    let start = async |storage: &StorageConnection| {
        world
            .app
            .post(format!("/sites/{}/backups", site.public_id))
            .acting_as(&world.owner)
            .json(json!({ "storage": storage.public_id }))
            .await
    };
    let still = async |storage: &StorageConnection| {
        let reason = format!(
            "{} still has the key of {}, because its last change of the .env is not in use yet. Finish that on its \
             Environment page, then try again.",
            site.domain, storage.name
        );
        start(storage)
            .await
            .assert_status(422)
            .assert_invalid_messages(&[("storage", &reason)]);
    };

    // It waits, and then it fails.
    let first = attach(&buckets[0]).await?;
    still(&world.connection).await;
    support::FakeRemote::new()
        .refusing("ssh: timed out")
        .install(&world.app);
    world.app.job(first).await.assert_succeeded();
    assert_eq!(Site::find_or_fail(site.id).await?.environment_status(), Some("failed"));
    still(&world.connection).await;

    // Another save on top forgets neither of the two before it, and a job of an older save ends nothing.
    let second = attach(&buckets[1]).await?;
    support::backups::remote(&support::backups::server("0.15.0")).install(&world.app);
    let third = attach(&buckets[1]).await?;
    world.app.job(second).await.assert_succeeded();
    still(&world.connection).await;
    still(&buckets[0]).await;

    // Where the backups are there already, the page names the site.
    let plan = create!(BackupPlan {
        team_id: world.team.id,
        site_id: site.id,
        storage_connection_id: Some(world.connection.id),
        every: BackupEvery::Daily,
        keep_days: 14_i16,
        time_zone: "UTC",
    })
    .await?;
    let page = async || world.app.get(PAGE).acting_as(&world.owner).await.assert_inertia();
    page()
        .await
        .equals("connections.0.sites_with_key", json!([site.domain]));

    world.app.job(third).await.assert_succeeded();
    let done = Site::find_or_fail(site.id).await?;
    assert_eq!(
        done.environment_status(),
        Some("applied"),
        "{:?}",
        done.environment_error
    );
    assert!(done.environment_before.is_none());
    page().await.has_count("connections.0.sites_with_key", 0);
    plan.delete().await?;
    // Only the app reads it.
    let page = format!("/sites/{}/environment", site.public_id);
    support::assert_page_hides(&world.app, &world.owner, &page, &[ACCESS_KEY, "environment_before"]).await;
    let logs = json!(AuditLog::query().get().await?).to_string();
    assert!(!logs.contains(ACCESS_KEY));
    start(&world.connection).await.assert_redirect();
    Ok(())
}

#[laravel::test]
async fn the_time_of_a_test_has_the_look_up_in_it(_app: Application) -> laravel::Result<()> {
    let keys = StorageKeys {
        access_key: "not-a-real-key".into(),
        secret_key: "not-a-real-secret".into(),
    };
    let place = Place {
        endpoint: "https://storage.invalid",
        region: "auto",
        bucket: "files",
        prefix: None,
        keys: &keys,
    };
    let result = object_storage::test_within(Duration::ZERO, place, &Resolver::silent(), false).await;
    let error = result.unwrap_err().to_string();
    assert!(error.starts_with("storage.invalid answered too slowly"), "{error}");
    Ok(())
}

/// The test of an edit takes seconds. What somebody else saved in them must not be lost, and the copies have to
/// follow it.
#[laravel::test(app = local_storage)]
async fn an_edit_does_not_write_over_a_newer_one(app: Application) -> laravel::Result<()> {
    let s3 = FakeS3::start();
    let (owner, team) = support::owner().await?;
    let connection = connection(&team, &s3.endpoint).await?;
    let form = json!({
        "name": "Backups", "endpoint": s3.endpoint, "region": REGION, "bucket": BUCKET, "prefix": "mine",
        "access_key": "", "secret_key": "",
    });
    s3.set(Mode::Holds("PUT"));
    let edit = app
        .put(format!("{PAGE}/{}", connection.public_id))
        .acting_as(&owner)
        .json(form);
    let other = async {
        while s3.seen().is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let mut row = connection.clone();
        update!(row { prefix: "theirs" }).await?;
        s3.set(Mode::Works);
        laravel::Result::<()>::Ok(())
    };
    let (answer, saved_by_other) = tokio::join!(edit.into_future(), other);
    saved_by_other?;
    answer.assert_status(422).assert_invalid(&["test"]);
    assert_eq!(saved(&team).await?.prefix.as_deref(), Some("theirs"));
    Ok(())
}

#[laravel::test]
async fn the_storage_of_the_newest_backup_is_offered_first(app: Application) -> laravel::Result<()> {
    let world = World::ready(app).await?;
    let mut archive = connection(&world.team, &world.s3.endpoint).await?;
    update!(archive { name: "Archive" }).await?;
    for storage in [archive.id, world.connection.id] {
        create!(Backup {
            team_id: world.team.id,
            site_id: Some(world.site.id),
            storage_connection_id: Some(storage),
            kind: BackupKind::Database,
            site_name: "shop",
            domain: "shop.example.com",
            database_name: "shop",
            actor: "The schedule",
            status: BackupStatus::Succeeded,
            trigger: BackupTrigger::Schedule,
            public_key: "age1example",
        })
        .await?;
    }
    let page = world.app.get("/backups").acting_as(&world.owner).await;
    page.assert_inertia()
        .equals("storage.0.id", world.connection.public_id)
        .equals("storage.1.id", archive.public_id);
    Ok(())
}
