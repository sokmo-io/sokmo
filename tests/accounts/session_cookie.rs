//! The cookie of the session belongs to this panel alone: no neighbour in the DNS and no other panel on the
//! same computer can take its place.

use crate::support;
use app::models::User;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

const KEY: &str = "base64:AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
const OTHER_KEY: &str = "base64:Hx4dHBsaGRgXFhUUExIREA8ODQwLCgkIBwYFBAMCAQA=";

fn panel(url: &str, key: &str) -> Application {
    app::testing::configure()
        .with_env("APP_NAME", "Sokmo")
        .with_env("APP_URL", url)
        .with_env("APP_KEY", key)
        .create()
}

fn on_https() -> Application {
    app::testing::configure()
        .with_env("APP_NAME", "Sokmo")
        .with_env("APP_URL", "https://panel.203-0-113-10.sslip.io")
        // Would send the cookie to every name below, and browsers refuse it together with `__Host-`.
        .with_env("SESSION_DOMAIN", "sslip.io")
        .with_env("SESSION_PATH", "/panel")
        .create()
}

fn on_localhost() -> Application {
    panel("http://localhost:8000", KEY)
}

async fn sign_in(app: &Application, user: &User) -> TestResponse {
    let response = app
        .post("/login")
        .form([("email", user.email.as_str()), ("password", "password")])
        .await;
    response.assert_authenticated_as(user);
    response
}

fn name(app: &Application) -> String {
    app.config().session.cookie.clone()
}

/// The whole line that sets a cookie, as the browser gets it.
fn line(response: &TestResponse, name: &str) -> String {
    response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with(&format!("{name}=")))
        .unwrap_or_else(|| panic!("no cookie {name}"))
        .to_owned()
}

#[laravel::test(app = on_https)]
async fn over_https_the_session_is_bound_to_this_host(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let signed_in = sign_in(&app, &user).await;

    let set = line(&signed_in, "__Host-sokmo_session");
    let given: Vec<&str> = set.split("; ").skip(1).collect();
    for expected in ["Secure", "HttpOnly", "SameSite=Lax", "Path=/"] {
        assert!(given.contains(&expected), "{expected} in {given:?}");
    }
    assert!(!set.contains("Domain"), "{given:?}");

    // The next page still knows the person.
    app.get("/settings/security")
        .with_cookies_from(&signed_in)
        .await
        .assert_ok()
        .assert_authenticated_as(&user);
    Ok(())
}

#[laravel::test(app = on_https)]
async fn a_session_under_the_name_that_a_neighbour_can_set_counts_for_nothing(app: Application) -> laravel::Result<()> {
    let (somebody, _) = support::owner().await?;
    let theirs = sign_in(&app, &somebody).await.cookie(&name(&app)).unwrap();

    // Any name below sslip.io can set this one for all of sslip.io, with a session of its own in it.
    app.get("/settings/security")
        .cookie("sokmo_session", &theirs)
        .await
        .assert_redirect_to("/login")
        .assert_guest();
    Ok(())
}

#[laravel::test(app = on_localhost)]
async fn over_http_there_is_no_prefix(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let signed_in = sign_in(&app, &user).await;

    let name = name(&app);
    assert!(name.starts_with("sokmo_session"), "{name}");
    let set = line(&signed_in, &name);
    assert!(!set.contains("Secure"), "{set}");
    app.get("/settings/security")
        .with_cookies_from(&signed_in)
        .await
        .assert_ok()
        .assert_authenticated_as(&user);
    Ok(())
}

/// An https address counts more than a setting from before.
#[test]
fn an_https_address_always_has_the_prefix() {
    let app = app::testing::configure()
        .with_env("APP_URL", "https://panel.example.com")
        .with_env("SESSION_SECURE_COOKIE", "false")
        .create();
    assert_eq!(name(&app), "__Host-sokmo_session");
    assert_eq!(app.config().session.secure, Some(true));
}

/// All three cookies of a panel, as the browser gets them.
async fn cookies_of(app: &Application, user: &User) -> Vec<String> {
    let signed_in = app
        .post("/login")
        .json(json!({"email": user.email, "password": "password", "remember": true}))
        .await;
    signed_in.assert_authenticated_as(user);
    let mut names: Vec<String> = signed_in
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok()?.split_once('='))
        .map(|(name, _)| name.to_owned())
        .filter(|name| name.contains("sokmo_"))
        .collect();
    names.sort();
    names
}

fn on_another_port() -> Application {
    panel("https://panel.example.com:8443", KEY)
}

#[laravel::test(app = on_another_port)]
async fn every_cookie_of_a_panel_on_another_port_has_its_mark(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let names = cookies_of(&app, &user).await;
    let mark = name(&app).strip_prefix("__Host-sokmo_session_").map(str::to_owned);
    let mark = mark.unwrap_or_else(|| panic!("no mark in {names:?}"));
    for base in ["device", "known", "session"] {
        let expected = format!("__Host-sokmo_{base}_{mark}");
        assert!(names.contains(&expected), "{expected} in {names:?}");
    }
    Ok(())
}

#[laravel::test(app = on_https)]
async fn without_a_port_the_names_have_no_mark(app: Application) -> laravel::Result<()> {
    let (user, _) = support::owner().await?;
    let names = cookies_of(&app, &user).await;
    for base in ["device", "known", "session"] {
        let expected = format!("__Host-sokmo_{base}");
        assert!(names.contains(&expected), "{expected} in {names:?}");
    }
    Ok(())
}

#[test]
fn two_https_panels_on_one_name_have_a_cookie_each() {
    let here = name(&panel("https://panel.example.com:8443", KEY));
    assert!(here.starts_with("__Host-sokmo_session_"), "{here}");
    assert_ne!(here, name(&panel("https://panel.example.com:9443", KEY)));
    assert_ne!(here, name(&panel("https://panel.example.com", KEY)));
    assert_eq!(
        name(&panel("https://panel.example.com:443", KEY)),
        "__Host-sokmo_session"
    );
}

/// Cookies do not know ports, so `localhost:8000` and `localhost:8001` share them.
#[test]
fn two_panels_on_one_computer_have_a_cookie_each() {
    let here = name(&panel("http://localhost:8000", KEY));
    assert_eq!(
        here,
        name(&panel("http://localhost:8000", KEY)),
        "the same after a restart"
    );
    assert_ne!(
        here,
        name(&panel("http://localhost:8001", KEY)),
        "a copy with the same key"
    );
    assert_ne!(
        here,
        name(&panel("http://localhost:8000", OTHER_KEY)),
        "another panel through a tunnel"
    );
    assert!(!here.contains("AAECAwQF"), "nothing of the key");
}
