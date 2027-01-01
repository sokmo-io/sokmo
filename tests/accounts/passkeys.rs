use crate::support::SignsIn as _;
use app::models::{AuditLog, Passkey, RememberedDevice, Team, TeamRole, User};
use base64ct::{Base64UrlUnpadded, Encoding};
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;
use sha2::{Digest, Sha256};
use url::Url;
use webauthn_authenticator_rs::{WebauthnAuthenticator, softpasskey::SoftPasskey};

const ORIGIN: &str = "https://panel.example.com";
const KEYS: &str = "/settings/security/passkeys";
const OPTIONS: &str = "/login/passkey/options";
const LOGIN: &str = "/login/passkey";

fn panel() -> Application {
    app::testing::configure().with_env("APP_URL", ORIGIN).create()
}

fn required() -> Application {
    app::testing::configure()
        .with_env("APP_URL", ORIGIN)
        .with_env("SOKMO_REQUIRE_TWO_FACTOR", "true")
        .create()
}

struct Device {
    key: SoftPasskey,
    handle: Value,
    id: String,
}

impl Device {
    async fn enroll(app: &Application, user: &User) -> Self {
        let page = app.get("/settings/security").signed_in_as(user).await;
        Self::enroll_from(app, user, &page).await.0
    }

    /// Adds the key in the browser that shows this page.
    async fn enroll_from(app: &Application, user: &User, page: &TestResponse) -> (Self, TestResponse) {
        let start = app
            .post(format!("{KEYS}/options"))
            .signed_in_as(user)
            .with_cookies_from(page)
            .await;
        let mut options = start.assert_ok().json();
        assert_eq!(options["publicKey"]["rp"]["id"], "panel.example.com");
        let handle = options["publicKey"]["user"]["id"].clone();
        let selection = &mut options["publicKey"]["authenticatorSelection"];
        assert_eq!(selection["residentKey"], "required");
        assert_eq!(selection["userVerification"], "required");

        // SoftPasskey signs real assertions but has no resident storage. Supply the
        // credential and account handle ourselves when simulating the browser picker.
        selection["requireResidentKey"] = json!(false);
        selection["residentKey"] = json!("discouraged");
        let mut key = SoftPasskey::new(true);
        let made = key
            .do_registration(Url::parse(ORIGIN).unwrap(), serde_json::from_value(options).unwrap())
            .unwrap();
        let credential = serde_json::to_string(&made).unwrap();
        let added = app
            .post(KEYS)
            .signed_in_as(user)
            .with_cookies_from(&start)
            .form([("name", "Laptop"), ("credential", credential.as_str())])
            .await;
        added
            .assert_redirect_to("/settings/security")
            .assert_session_missing("passkey.registration");
        let device = Self {
            key,
            handle,
            id: made.id,
        };
        (device, added)
    }

    fn sign(&mut self, start: &TestResponse, origin: &str) -> String {
        let mut options = start.assert_ok().json();
        assert_eq!(options["publicKey"]["userVerification"], "required");
        options["publicKey"]["allowCredentials"] = json!([{"type":"public-key", "id":self.id}]);
        let assertion = self
            .key
            .do_authentication(Url::parse(origin).unwrap(), serde_json::from_value(options).unwrap())
            .unwrap();
        let mut answer = serde_json::to_value(assertion).unwrap();
        answer["response"]["userHandle"] = self.handle.clone();
        answer.to_string()
    }
}

async fn owner() -> laravel::Result<User> {
    User::factory().with_role(TeamRole::Owner).create().await
}

async fn enable_totp(user: &mut User) -> laravel::Result<()> {
    update!(user {
        two_factor_secret: Some(app::services::two_factor::new_secret()),
        two_factor_confirmed_at: laravel::now(),
    })
    .await?;
    Ok(())
}

#[laravel::test(app = panel)]
async fn a_team_on_the_panel_server_lands_on_sites_after_a_passkey(app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    let team = Team::find_or_fail(user.current_team_id).await?;
    crate::support::server_with_site(&team, true).await?;
    let mut device = Device::enroll(&app, &user).await;
    let options = app.post(OPTIONS).json(json!({})).await;
    app.post(LOGIN)
        .with_cookies_from(&options)
        .form([("credential", device.sign(&options, ORIGIN))])
        .await
        .assert_authenticated_as(&user)
        .assert_redirect_to("/sites");
    Ok(())
}

#[laravel::test(app = panel)]
async fn discoverable_login_skips_totp_updates_usage_and_records_the_method(app: Application) -> laravel::Result<()> {
    let mut user = owner().await?;
    enable_totp(&mut user).await?;
    let mut device = Device::enroll(&app, &user).await;
    let saved = Passkey::query().first_or_fail().await?;
    assert!(saved.last_used_at.is_none());
    let options = app.post(OPTIONS).json(json!({})).await;
    let response = device.sign(&options, ORIGIN);
    app.post(LOGIN)
        .with_cookies_from(&options)
        .form([("credential", response.as_str())])
        .await
        .assert_authenticated_as(&user)
        .assert_redirect_to("/")
        .assert_session_missing("two_factor.login");
    let used = Passkey::find_or_fail(saved.id).await?;
    assert!(used.last_used_at.is_some());
    assert_ne!(saved.credential, used.credential);
    let log = AuditLog::query()
        .filter(AuditLog::action.eq("login"))
        .first_or_fail()
        .await?;
    assert_eq!(log.meta, Some(json!({"method":"passkey"})));
    Ok(())
}

#[laravel::test(app = panel)]
async fn wrong_origin_consumes_the_challenge_and_old_challenges_expire(app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    let mut device = Device::enroll(&app, &user).await;
    let start = app.post(OPTIONS).json(json!({})).await;
    let wrong = device.sign(&start, "https://panel.example.com:8443");
    let valid = device.sign(&start, ORIGIN);
    let failed = app
        .post(LOGIN)
        .with_cookies_from(&start)
        .json(json!({"credential":wrong}))
        .await;
    failed
        .assert_guest()
        .assert_invalid(&["passkey"])
        .assert_session_missing("passkey.authentication");
    app.post(LOGIN)
        .with_cookies_from(&start)
        .json(json!({"credential":valid}))
        .await
        .assert_guest()
        .assert_invalid_messages(&[("passkey", "expired")]);

    let start = app.post(OPTIONS).json(json!({})).await;
    let expired = device.sign(&start, ORIGIN);
    app.travel(6.minutes());
    app.post(LOGIN)
        .with_cookies_from(&start)
        .json(json!({"credential":expired}))
        .await
        .assert_guest()
        .assert_invalid_messages(&[("passkey", "expired")]);
    assert!(Passkey::query().first_or_fail().await?.last_used_at.is_none());
    Ok(())
}

#[laravel::test(app = panel)]
async fn a_passkey_alone_requires_a_second_step_bound_to_the_password_owner(app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    let mut device = Device::enroll(&app, &user).await;
    let other = owner().await?;
    let mut unrelated = Device::enroll(&app, &other).await;

    let login = app
        .post("/login")
        .form([("email", user.email.as_str()), ("password", "password")])
        .await;
    login.assert_guest().assert_redirect_to("/two-factor-challenge");
    app.get("/two-factor-challenge")
        .with_cookies_from(&login)
        .await
        .assert_inertia()
        .equals("has_passkey", true)
        .equals("has_totp", false)
        .equals("has_recovery", true)
        .etc();
    let start = app
        .post(OPTIONS)
        .with_cookies_from(&login)
        .json(json!({"second_factor":true}))
        .await;
    let wrong = unrelated.sign(&start, ORIGIN);
    let failed = app
        .post(LOGIN)
        .with_cookies_from(&start)
        .json(json!({"credential":wrong}))
        .await;
    failed.assert_guest().assert_invalid(&["passkey"]);
    let retry = app
        .post(OPTIONS)
        .with_cookies_from(&failed)
        .json(json!({"second_factor":true}))
        .await;
    let valid = device.sign(&retry, ORIGIN);
    app.post(LOGIN)
        .with_cookies_from(&retry)
        .form([("credential", valid)])
        .await
        .assert_authenticated_as(&user)
        .assert_session_missing("two_factor.login");
    Ok(())
}

#[laravel::test(app = required)]
async fn the_last_factor_is_protected_in_both_directions(app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    Device::enroll(&app, &user).await;
    let mut user = User::find_or_fail(user.id).await?;
    app.get("/").signed_in_as(&user).await.assert_ok();
    let key = Passkey::query().first_or_fail().await?;
    let path = format!("{KEYS}/{}", key.id);
    app.delete(&path)
        .signed_in_as(&user)
        .form([("password", "password")])
        .await
        .assert_invalid(&["password"]);
    app.assert_model_exists(&key).await;
    enable_totp(&mut user).await?;
    app.delete(&path)
        .signed_in_as(&user)
        .form([("password", "wrong")])
        .await
        .assert_invalid(&["password"]);
    app.delete(&path)
        .signed_in_as(&user)
        .form([("password", "password")])
        .await
        .assert_redirect_to("/settings/security");
    app.assert_model_missing(&key).await;
    let user = User::find_or_fail(user.id).await?;
    assert!(user.passkey_handle.is_none());
    app.delete("/settings/two-factor")
        .signed_in_as(&user)
        .form([("password", "password")])
        .await
        .assert_invalid(&["password"]);
    assert!(User::find_or_fail(user.id).await?.has_totp());
    Ok(())
}

#[laravel::test(app = panel)]
async fn passkeys_are_private_to_the_owner_and_limited_to_ten(app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    Device::enroll(&app, &user).await;
    let user = User::find_or_fail(user.id).await?;
    let other = owner().await?;
    let key = Passkey::query().first_or_fail().await?;
    let path = format!("{KEYS}/{}", key.id);
    app.patch(&path)
        .signed_in_as(&other)
        .form([("name", "Phone")])
        .await
        .assert_not_found();
    app.delete(&path)
        .acting_as(&other)
        .form([("password", "password")])
        .await
        .assert_not_found();
    app.patch(&path)
        .signed_in_as(&user)
        .form([("name", "Phone")])
        .await
        .assert_redirect_to("/settings/security");
    app.get("/settings/security")
        .signed_in_as(&user)
        .await
        .assert_inertia()
        .equals("passkeys.0.name", "Phone")
        .missing("passkeys.0.credential")
        .equals("two_factor.enabled", true)
        .etc();
    for i in 1..10 {
        create!(Passkey {
            user_id: user.id,
            name: "Another",
            credential_id: format!("other-{i}"),
            credential: key.credential.clone()
        })
        .await?;
    }
    app.post(format!("{KEYS}/options"))
        .signed_in_as(&user)
        .json(json!({}))
        .await
        .assert_invalid(&["passkey"]);
    Ok(())
}

#[laravel::test(app = panel)]
async fn an_older_signature_counter_is_rejected_even_with_a_fresh_challenge(app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    let mut device = Device::enroll(&app, &user).await;
    let first = app.post(OPTIONS).json(json!({})).await;
    let second = app.post(OPTIONS).json(json!({})).await;
    let older = device.sign(&first, ORIGIN);
    let newer = device.sign(&second, ORIGIN);

    app.post(LOGIN)
        .with_cookies_from(&second)
        .json(json!({"credential": newer}))
        .await
        .assert_authenticated_as(&user);
    app.post(LOGIN)
        .with_cookies_from(&first)
        .json(json!({"credential": older}))
        .await
        .assert_guest()
        .assert_invalid(&["passkey"]);
    Ok(())
}

#[laravel::test(app = panel)]
async fn registration_is_session_bound_and_passkey_login_is_throttled(app: Application) -> laravel::Result<()> {
    // A slow machine must not get an attempt back.
    app.freeze_time();
    app.post(format!("{KEYS}/options")).await.assert_redirect_to("/login");
    let owner = owner().await?;
    app.post(KEYS)
        .signed_in_as(&owner)
        .json(json!({"name":"Laptop", "credential":"{}"}))
        .await
        .assert_invalid(&["passkey"]);
    app.post(OPTIONS)
        .json(json!({"second_factor":true}))
        .await
        .assert_invalid(&["passkey"]);
    for _ in 0..5 {
        app.post(LOGIN)
            .json(json!({"credential":"{}"}))
            .await
            .assert_invalid(&["passkey"]);
    }
    app.post(LOGIN)
        .json(json!({"credential":"{}"}))
        .await
        .assert_status(429)
        .assert_guest();
    Ok(())
}

#[laravel::test(app = panel)]
async fn a_passkey_confirms_for_its_owner_only(app: Application) -> laravel::Result<()> {
    const CONFIRM: &str = "/confirm/passkey";
    let user = owner().await?;
    let mut device = Device::enroll(&app, &user).await;
    let user = User::find_or_fail(user.id).await?;
    let other = owner().await?;
    let mut strangers = Device::enroll(&app, &other).await;
    let visit = app
        .post("/login")
        .json(json!({"email": user.email, "password": "password"}))
        .await;
    let sign_in = app
        .post(OPTIONS)
        .with_cookies_from(&visit)
        .json(json!({"second_factor": true}))
        .await;
    let browser = app
        .post(LOGIN)
        .with_cookies_from(&sign_in)
        .json(json!({"credential": device.sign(&sign_in, ORIGIN)}))
        .await;
    browser.assert_authenticated_as(&user);
    app.travel(16.minutes());
    let ask = async || {
        app.post("/settings/ssh-keys")
            .with_cookies_from(&browser)
            .json(json!({}))
            .await
    };
    ask()
        .await
        .assert_status(423)
        .assert_header("x-sokmo-confirm", "password passkey");

    let start = async || app.post(format!("{CONFIRM}/options")).with_cookies_from(&browser).await;
    let answer = async |credential: String| {
        app.post(CONFIRM)
            .with_cookies_from(&browser)
            .json(json!({"credential": credential}))
            .await
    };
    let options = start().await;
    answer(strangers.sign(&options, ORIGIN))
        .await
        .assert_invalid(&["passkey"]);
    ask().await.assert_status(423);

    let options = start().await;
    let credential = device.sign(&options, ORIGIN);
    answer(credential.clone()).await.assert_no_content();
    ask().await.assert_status(422);
    answer(credential).await.assert_invalid(&["passkey"]);
    let logins = AuditLog::query().filter(AuditLog::action.eq("login")).count().await?;
    assert_eq!(logins, 1, "confirming is not a sign-in");
    Ok(())
}

#[laravel::test(app = panel)]
async fn passkey_sign_in_can_remember_the_device_and_passkey_changes_forget_it(
    app: Application,
) -> laravel::Result<()> {
    const COOKIE: &str = "__Host-sokmo_device";
    let user = owner().await?;
    let mut device = Device::enroll(&app, &user).await;
    let sign_in = async |device: &mut Device, remember: bool| {
        let start = app.post(OPTIONS).json(json!({})).await;
        app.post(LOGIN)
            .with_cookies_from(&start)
            .json(json!({"credential": device.sign(&start, ORIGIN), "remember": remember}))
            .await
    };
    sign_in(&mut device, false).await.assert_cookie_expired(COOKIE);
    assert_eq!(RememberedDevice::query().count().await?, 0);
    let here = sign_in(&mut device, true).await;
    let there = sign_in(&mut device, true).await;
    there.assert_cookie_present(COOKIE);
    assert_eq!(RememberedDevice::query().count().await?, 2);

    let start = app.post(format!("{KEYS}/options")).with_cookies_from(&here).await;
    let mut options = start.assert_ok().json();
    options["publicKey"]["authenticatorSelection"]["requireResidentKey"] = json!(false);
    options["publicKey"]["authenticatorSelection"]["residentKey"] = json!("discouraged");
    options["publicKey"]["excludeCredentials"] = json!([]);
    let made = SoftPasskey::new(true)
        .do_registration(Url::parse(ORIGIN).unwrap(), serde_json::from_value(options).unwrap())
        .unwrap();
    let added = app
        .post(KEYS)
        .with_cookies_from(&here)
        .form([
            ("name", "Phone".to_owned()),
            ("credential", serde_json::to_string(&made).unwrap()),
        ])
        .await;
    added
        .assert_redirect_to("/settings/security")
        .assert_cookie_expired(COOKIE);
    assert_eq!(RememberedDevice::query().count().await?, 0);
    app.get("/settings/security")
        .with_cookies_from(&added)
        .await
        .assert_ok();
    app.get("/settings/security")
        .with_cookies_from(&there)
        .await
        .assert_redirect_to("/login");

    sign_in(&mut device, true).await.assert_cookie_present(COOKIE);
    let key = Passkey::query().order_by(Passkey::id.desc()).first_or_fail().await?;
    app.delete(format!("{KEYS}/{}", key.id))
        .with_cookies_from(&added)
        .form([("password", "password")])
        .await
        .assert_redirect_to("/settings/security");
    assert_eq!(RememberedDevice::query().count().await?, 0);
    Ok(())
}

#[laravel::test(app = required)]
async fn the_page_they_came_for_opens_after_the_first_passkey(app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    let asked = app
        .get("/github?organization=acme")
        .acting_as(&user)
        .header("accept", "text/html")
        .await;
    asked.assert_redirect_to("/settings/security");
    let (_, added) = Device::enroll_from(&app, &user, &asked).await;

    let user = User::find_or_fail(user.id).await?;
    let page = app
        .get("/settings/security")
        .acting_as(&user)
        .with_cookies_from(&added)
        .await;
    let shown = page.assert_ok().assert_inertia();
    assert_eq!(shown.page().component, "Auth/SecondFactor");
    let two_factor = &shown.page().props["two_factor"];
    assert_eq!(two_factor["required"], json!(false));
    assert_eq!(two_factor["next"], json!("/github?organization=acme"));
    assert!(shown.page().flash.contains_key("recovery_codes"));
    app.get("/github?organization=acme")
        .acting_as(&user)
        .with_cookies_from(&page)
        .await
        .assert_ok();
    Ok(())
}

/// The kind of key that LastPass makes: RSA with 3072 bits.
struct RsaDevice {
    folder: tempfile::TempDir,
    modulus: Vec<u8>,
}

impl RsaDevice {
    const ID: [u8; 16] = [7; 16];
    const PRESENT_AND_VERIFIED: u8 = 0x05;

    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        openssl(&folder, &["genrsa", "-out", "key.pem", "3072"]);
        let modulus = openssl(&folder, &["rsa", "-in", "key.pem", "-noout", "-modulus"]);
        let modulus = String::from_utf8(modulus).unwrap();
        let modulus = hex::decode(modulus.trim().trim_start_matches("Modulus=")).unwrap();
        assert_eq!(modulus.len(), 384);
        Self { folder, modulus }
    }

    fn client_data(kind: &str, start: &TestResponse) -> String {
        let options = start.assert_ok().json();
        json!({"type": kind, "challenge": options["publicKey"]["challenge"], "origin": ORIGIN}).to_string()
    }

    fn head(flags: u8) -> Vec<u8> {
        let mut data = Sha256::digest("panel.example.com").to_vec();
        data.push(flags);
        data.extend([0; 4]);
        data
    }

    fn register(&self, start: &TestResponse, flags: u8) -> String {
        let mut data = Self::head(flags | 0x40);
        data.extend([0; 16]);
        data.extend([0, 16]);
        data.extend(Self::ID);
        // {1: 3, 3: -257, -1: modulus, -2: 65537}
        data.extend([0xa4, 0x01, 0x03, 0x03, 0x39, 0x01, 0x00, 0x20, 0x59, 0x01, 0x80]);
        data.extend(&self.modulus);
        data.extend([0x21, 0x43, 0x01, 0x00, 0x01]);
        let mut attestation = b"\xa3\x63fmt\x64none\x67attStmt\xa0\x68authData\x59".to_vec();
        attestation.extend(u16::try_from(data.len()).unwrap().to_be_bytes());
        attestation.extend(data);
        let id = Base64UrlUnpadded::encode_string(&Self::ID);
        json!({
            "id": id, "rawId": id, "type": "public-key",
            "response": {
                "clientDataJSON": Base64UrlUnpadded::encode_string(Self::client_data("webauthn.create", start).as_bytes()),
                "attestationObject": Base64UrlUnpadded::encode_string(&attestation),
            },
        })
        .to_string()
    }

    fn sign(&self, start: &TestResponse, handle: &Value) -> String {
        let client = Self::client_data("webauthn.get", start);
        let head = Self::head(Self::PRESENT_AND_VERIFIED);
        let signed = [head.as_slice(), Sha256::digest(&client).as_slice()].concat();
        std::fs::write(self.folder.path().join("data"), signed).unwrap();
        let signature = openssl(&self.folder, &["dgst", "-sha256", "-sign", "key.pem", "data"]);
        let id = Base64UrlUnpadded::encode_string(&Self::ID);
        json!({
            "id": id, "rawId": id, "type": "public-key",
            "response": {
                "clientDataJSON": Base64UrlUnpadded::encode_string(client.as_bytes()),
                "authenticatorData": Base64UrlUnpadded::encode_string(&head),
                "signature": Base64UrlUnpadded::encode_string(&signature),
                "userHandle": handle,
            },
        })
        .to_string()
    }
}

fn openssl(folder: &tempfile::TempDir, args: &[&str]) -> Vec<u8> {
    let run = std::process::Command::new("openssl")
        .args(args)
        .current_dir(folder)
        .output()
        .unwrap();
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    run.stdout
}

#[laravel::test(app = panel)]
async fn a_passkey_with_a_long_rsa_key_works(app: Application) -> laravel::Result<()> {
    let user = owner().await?;
    let device = RsaDevice::new();
    let start = app.post(format!("{KEYS}/options")).signed_in_as(&user).await;
    let credential = device.register(&start, RsaDevice::PRESENT_AND_VERIFIED);
    app.post(KEYS)
        .signed_in_as(&user)
        .with_cookies_from(&start)
        .form([("name", "LastPass"), ("credential", credential.as_str())])
        .await
        .assert_redirect_to("/settings/security");
    assert_eq!(Passkey::query().count().await?, 1);

    let options = app.post(OPTIONS).json(json!({})).await;
    let answer = device.sign(&options, &start.json()["publicKey"]["user"]["id"]);
    app.post(LOGIN)
        .with_cookies_from(&options)
        .form([("credential", answer.as_str())])
        .await
        .assert_authenticated_as(&user);
    Ok(())
}

#[laravel::test(app = panel)]
async fn a_refused_passkey_says_why_when_the_browser_names_no_page(app: Application) -> laravel::Result<()> {
    let mut user = owner().await?;
    enable_totp(&mut user).await?;
    // Loaded last, in another tab.
    let overview = app.get("/").signed_in_as(&user).await;
    overview.assert_ok();
    let start = app
        .post(format!("{KEYS}/options"))
        .signed_in_as(&user)
        .with_cookies_from(&overview)
        .await;
    // Made without a fingerprint, face or PIN.
    let credential = RsaDevice::new().register(&start, 0x01);
    let refused = app
        .post(KEYS)
        .signed_in_as(&user)
        .with_cookies_from(&start)
        .form([("name", "LastPass"), ("credential", credential.as_str())])
        .await;
    refused.assert_redirect_to("/settings/security");
    let page = app
        .get("/settings/security")
        .acting_as(&user)
        .with_cookies_from(&refused)
        .await;
    let shown = page.assert_ok().assert_inertia();
    let reason = shown.page().props["errors"]["passkey"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        reason.starts_with("This passkey does not confirm that it is you."),
        "{reason}"
    );
    assert_eq!(Passkey::query().count().await?, 0);
    Ok(())
}
