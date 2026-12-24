//! The Storage page: connecting a bucket, testing it against a local S3 server, and attaching it
//! to a site.

use crate::support;

use std::net::IpAddr;

use crate::support::s3::{ACCESS_KEY, BUCKET, FakeS3, Mode, REGION, SECRET_KEY, connection, local_storage};
use app::jobs::PushEnvironment;
use app::models::{AuditLog, SetupStatus, Site, StorageConnection, Team, TeamRole, User};
use app::services::public_http::Resolver;
use laravel::http::client;
use laravel::model::update;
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
        (
            Mode::Refuses("POST", 403, "AccessDenied"),
            "Give it the right PutObject",
        ),
        (
            Mode::RefusesParts(403, "AccessDenied"),
            "Give it the right ListMultipartUploadParts",
        ),
        (
            Mode::RefusesUploads(403, "AccessDenied"),
            "Give it the right ListBucketMultipartUploads",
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
