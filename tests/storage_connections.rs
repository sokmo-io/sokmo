//! Settings → Storage: connecting a bucket, testing it against a local S3 server, and attaching it
//! to a site.

mod support;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use app::jobs::PushEnvironment;
use app::models::{AuditLog, SetupStatus, Site, StorageConnection, StorageKeys, Team, TeamRole, User};
use app::services::public_http::Resolver;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use sha2::{Digest, Sha256};

const PAGE: &str = "/settings/storage";
const ACCESS_KEY: &str = "TESTACCESSKEY0000WXYZ";
const SECRET_KEY: &str = "test+secret/key=0123456789";
const REGION: &str = "eu-west-1";
const BUCKET: &str = "acme-files";

/// How the fake server misbehaves.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Works,
    /// Answers `method` with this status and S3 error code, and repeats the access key in the message.
    Refuses(&'static str, u16, &'static str),
    /// Sends `method` to another address.
    Redirects(&'static str),
    /// Never stops answering a read.
    Floods,
    Hangs,
}

/// A small S3 server on this machine. It checks every signature with its own code, not the signer's.
struct FakeS3 {
    endpoint: String,
    objects: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    seen: Arc<Mutex<Vec<String>>>,
    mode: Arc<Mutex<Mode>>,
}

impl FakeS3 {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let server = Self {
            endpoint,
            objects: Arc::default(),
            seen: Arc::default(),
            mode: Arc::new(Mutex::new(Mode::Works)),
        };
        let (objects, seen, mode) = (server.objects.clone(), server.seen.clone(), server.mode.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mode = *mode.lock().unwrap();
                answer(stream, mode, &objects, &seen);
            }
        });
        server
    }

    fn set(&self, mode: Mode) {
        *self.mode.lock().unwrap() = mode;
        self.seen.lock().unwrap().clear();
        self.objects.lock().unwrap().clear();
    }

    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }

    fn is_empty(&self) -> bool {
        self.objects.lock().unwrap().is_empty()
    }
}

fn answer(mut stream: TcpStream, mode: Mode, objects: &Mutex<HashMap<String, Vec<u8>>>, seen: &Mutex<Vec<String>>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next().unwrap().to_owned(), parts.next().unwrap().to_owned());
    let mut headers = HashMap::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let Some((name, value)) = line.trim_end().split_once(':') else {
            break;
        };
        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
    }
    let length = headers
        .get("content-length")
        .map_or(0, |length| length.parse().unwrap());
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    seen.lock().unwrap().push(format!("{method} {path}"));

    let error =
        |code: &str| format!("<Error><Code>{code}</Code><Message>{ACCESS_KEY} is wrong</Message></Error>").into_bytes();
    let (status, location, body) = match mode {
        Mode::Refuses(refused, status, code) if refused == method => (status, None, error(code)),
        Mode::Redirects(target) => (307, Some(target), error("TemporaryRedirect")),
        Mode::Hangs => {
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(20));
                drop(stream);
            });
            return;
        }
        Mode::Floods if method == "GET" => {
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n");
            while stream.write_all(&[b'a'; 4096]).is_ok() {}
            return;
        }
        _ if !signed(&method, &path, &headers, &body) => (403, None, error("SignatureDoesNotMatch")),
        _ => {
            let mut objects = objects.lock().unwrap();
            match method.as_str() {
                "PUT" => {
                    objects.insert(path, body);
                    (200, None, Vec::new())
                }
                "GET" => objects
                    .get(&path)
                    .map_or((404, None, error("NoSuchKey")), |body| (200, None, body.clone())),
                _ => {
                    objects.remove(&path);
                    (204, None, Vec::new())
                }
            }
        }
    };
    let location = location.map_or(String::new(), |url| format!("location: {url}\r\n"));
    let head = format!(
        "HTTP/1.1 {status} Answer\r\nconnection: close\r\n{location}content-length: {}\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&body));
}

/// Signature version 4, worked out from the specification.
fn signed(method: &str, path: &str, headers: &HashMap<String, String>, body: &[u8]) -> bool {
    let (Some(authorization), Some(at)) = (headers.get("authorization"), headers.get("x-amz-date")) else {
        return false;
    };
    let part = |name: &str| {
        authorization
            .split([' ', ','])
            .find_map(|part| part.strip_prefix(name))
            .unwrap_or_default()
    };
    let day = &at[..8];
    let scope = format!("{day}/{REGION}/s3/aws4_request");
    let names = part("SignedHeaders=");
    let hash = hex::encode(Sha256::digest(body));
    if part("Credential=") != format!("{ACCESS_KEY}/{scope}")
        || !names.split(';').any(|name| name == "host")
        || headers.get("x-amz-content-sha256") != Some(&hash)
    {
        return false;
    }
    let canonical_headers: String = names
        .split(';')
        .map(|name| format!("{name}:{}\n", headers[name]))
        .collect();
    let canonical = format!("{method}\n{path}\n\n{canonical_headers}\n{names}\n{hash}");
    let text = format!(
        "AWS4-HMAC-SHA256\n{at}\n{scope}\n{}",
        hex::encode(Sha256::digest(canonical.as_bytes()))
    );
    let key = [day, REGION, "s3", "aws4_request"]
        .iter()
        .fold(format!("AWS4{SECRET_KEY}").into_bytes(), |key, part| {
            hmac(&key, part.as_bytes())
        });
    part("Signature=") == hex::encode(hmac(&key, text.as_bytes()))
}

fn hmac(key: &[u8], message: &[u8]) -> Vec<u8> {
    let mut block = [0; 64];
    block[..key.len()].copy_from_slice(key);
    let pad = |with: u8| block.map(|byte| byte ^ with);
    let inner = Sha256::new().chain_update(pad(0x36)).chain_update(message).finalize();
    Sha256::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize()
        .to_vec()
}

fn local_storage() -> Application {
    app::testing::configure()
        .with_env("SOKMO_STORAGE_ALLOW_PRIVATE_ENDPOINTS", "true")
        .create()
}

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

async fn connection(team: &Team, endpoint: &str) -> laravel::Result<StorageConnection> {
    create!(StorageConnection {
        team_id: team.id,
        name: "Backups",
        endpoint,
        region: REGION,
        bucket: BUCKET,
        prefix: Some("shop"),
        keys: (StorageKeys {
            access_key: ACCESS_KEY.to_owned(),
            secret_key: SECRET_KEY.to_owned(),
        }),
    })
    .await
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
        seen,
        [format!("PUT {path}"), format!("GET {path}"), format!("DELETE {path}")]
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
        .component("Settings/Storage")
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
            .assert_redirect_to(PAGE);
        let connection = saved(&team).await?;
        assert!(
            connection
                .test_error
                .as_deref()
                .unwrap_or_default()
                .contains("private or local")
        );
        connection.delete().await?;
    }
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn a_public_name_is_tested_at_its_checked_address(app: Application) -> laravel::Result<()> {
    app.swap(Resolver::fake(vec![IpAddr::from([203, 0, 113, 8])]));
    let http = client::fake()
        .prevent_stray_requests()
        .with("https://s3.example.com/*", 403);
    let (owner, team) = support::owner().await?;
    app.post(PAGE)
        .acting_as(&owner)
        .json(form("https://s3.example.com/"))
        .await
        .assert_redirect_to(PAGE);
    http.assert_sent_count(1);
    let sent = http.sent();
    assert!(
        sent[0]
            .url()
            .starts_with("https://s3.example.com/acme-files/shop/files/sokmo/")
    );
    assert!(
        saved(&team)
            .await?
            .test_error
            .unwrap_or_default()
            .contains("may not write")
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
    support::assert_page_hides(
        &app,
        &owner,
        &format!("/sites/{}", site.public_id),
        &[ACCESS_KEY, SECRET_KEY],
    )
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
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&deployer)
        .await
        .assert_inertia()
        .has_count("storage_connections", 0);

    assert!(Site::find_or_fail(site.id).await?.environment.is_none());
    queue.assert_nothing_pushed();
    assert!(diary().await?.is_empty());
    Ok(())
}
