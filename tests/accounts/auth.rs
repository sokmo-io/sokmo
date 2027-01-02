use crate::support;

use app::models::{TeamRole, User};
use laravel::testing::prelude::*;

#[laravel::test]
async fn guests_are_sent_to_the_login_page(app: Application) {
    for path in [
        "/",
        "/servers",
        "/servers/create",
        "/sites",
        "/sites/create",
        "/connections",
        "/agents",
        "/audit",
    ] {
        app.get(path).await.assert_redirect_to("/login");
    }
}

#[laravel::test]
async fn guests_cannot_submit_forms(app: Application) -> laravel::Result<()> {
    app.post("/servers")
        .form([
            ("name", "sg-prod-3"),
            ("ip_address", "203.0.113.30"),
            ("provider", "custom"),
        ])
        .await
        .assert_redirect_to("/login");
    app.post("/agents/tokens")
        .form([("name", "Claude Code"), ("scope", "admin")])
        .await
        .assert_redirect_to("/login");

    app.assert_database_empty("servers").await;
    app.assert_database_empty("access_tokens").await;

    Ok(())
}

#[laravel::test]
async fn the_login_page_renders(app: Application) {
    app.get("/login")
        .await
        .assert_ok()
        .assert_inertia()
        .component("Auth/Login")
        .equals("auth.user", json!(null))
        .equals("fleet.overall", "ok");
}

#[laravel::test]
async fn members_can_log_in_and_out(app: Application) -> laravel::Result<()> {
    let (user, _) = support::member(TeamRole::Owner).await?;

    let login = app
        .post("/login")
        .form([("email", user.email.as_str()), ("password", "password")])
        .await;
    login.assert_redirect_to("/").assert_authenticated_as(&user);

    app.get("/")
        .with_cookies_from(&login)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Overview")
        .equals("auth.user.email", user.email.as_str());

    let logout = app.post("/logout").with_cookies_from(&login).await;
    logout.assert_redirect_to("/login").assert_guest();

    app.get("/")
        .with_cookies_from(&logout)
        .await
        .assert_redirect_to("/login");

    Ok(())
}

#[laravel::test]
async fn behind_a_local_https_proxy_the_login_redirect_stays_on_https(app: Application) -> laravel::Result<()> {
    let (user, _) = support::member(TeamRole::Owner).await?;

    let login = app
        .post("/login")
        .header("x-forwarded-proto", "https")
        .header("x-forwarded-for", "203.0.113.7")
        .form([("email", user.email.as_str()), ("password", "password")])
        .await;

    let location = login.header("location").unwrap_or_default().to_owned();
    assert!(location.starts_with("https://"), "{location}");
    login.assert_authenticated_as(&user);

    Ok(())
}

#[laravel::test]
async fn forwarded_headers_from_other_addresses_are_ignored(app: Application) -> laravel::Result<()> {
    let (user, _) = support::member(TeamRole::Owner).await?;

    let login = app
        .post("/login")
        .with_ip([198, 51, 100, 9])
        .header("x-forwarded-proto", "https")
        .form([("email", user.email.as_str()), ("password", "password")])
        .await;

    let location = login.header("location").unwrap_or_default().to_owned();
    assert!(!location.starts_with("https://"), "{location}");

    Ok(())
}

#[laravel::test]
async fn a_wrong_password_is_rejected(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_role(TeamRole::Owner).create().await?;

    app.post("/login")
        .from("/login")
        .form([("email", user.email.as_str()), ("password", "not-the-password")])
        .await
        .assert_redirect_back_with_errors(&["email"])
        .assert_guest();

    Ok(())
}

#[laravel::test]
async fn login_attempts_are_throttled_per_email_and_ip(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_role(TeamRole::Owner).create().await?;

    for _ in 0..5 {
        app.post("/login")
            .form([("email", user.email.as_str()), ("password", "wrong-password")])
            .await
            .assert_invalid_messages(&[("email", "email or password is not right")]);
    }

    app.post("/login")
        .form([("email", user.email.as_str()), ("password", "password")])
        .await
        .assert_invalid_messages(&[("email", "Too many login attempts")])
        .assert_guest();

    app.post("/login")
        .with_ip([203, 0, 113, 99])
        .form([("email", user.email.as_str()), ("password", "password")])
        .await
        .assert_redirect_to("/")
        .assert_authenticated_as(&user);

    Ok(())
}

/// One customer has a whole IPv6 network, so another address in it is not another client.
#[laravel::test]
async fn login_attempts_from_one_ipv6_network_count_together(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_role(TeamRole::Owner).create().await?;
    let attempt = |ip: std::net::Ipv6Addr, password: &'static str| {
        app.post("/login")
            .with_ip(ip)
            .form([("email", user.email.as_str()), ("password", password)])
    };

    for host in 1..=5 {
        attempt([0x2001, 0xdb8, 0, 1, 0, 0, 0, host].into(), "wrong-password")
            .await
            .assert_invalid_messages(&[("email", "email or password is not right")]);
    }
    attempt([0x2001, 0xdb8, 0, 1, 9, 9, 9, 9].into(), "password")
        .await
        .assert_invalid_messages(&[("email", "Too many login attempts")]);
    attempt([0x2001, 0xdb8, 0, 2, 0, 0, 0, 1].into(), "password")
        .await
        .assert_authenticated_as(&user);
    Ok(())
}

/// Guessing one account from many IPs hits a per-email limit of 20 an hour. A client already
/// throttled on its own does not use that limit up, and a real sign-in does not reset it.
#[laravel::test]
async fn login_attempts_are_throttled_per_email_across_ips(app: Application) -> laravel::Result<()> {
    let user = User::factory().with_role(TeamRole::Owner).create().await?;

    // Five failures from one IP, then ten more it is throttled on: five count for the email.
    for attempt in 0..15 {
        let response = app
            .post("/login")
            .with_ip([198, 51, 100, 1])
            .form([("email", user.email.as_str()), ("password", "wrong-password")])
            .await;
        let message = if attempt < 5 {
            "email or password is not right"
        } else {
            "Too many login attempts"
        };
        response.assert_invalid_messages(&[("email", message)]);
    }

    // Fifteen more failures from three other IPs reach the per-email limit of 20.
    for ip in 2..=4 {
        for _ in 0..5 {
            app.post("/login")
                .with_ip([198, 51, 100, ip])
                .form([("email", user.email.as_str()), ("password", "wrong-password")])
                .await
                .assert_invalid_messages(&[("email", "email or password is not right")]);
        }
    }

    // A fresh IP with the right password is refused too.
    app.post("/login")
        .with_ip([198, 51, 100, 5])
        .form([("email", user.email.as_str()), ("password", "password")])
        .await
        .assert_invalid_messages(&[("email", "Too many login attempts")])
        .assert_guest();

    // An hour later the owner signs in.
    app.travel(61.minutes());
    app.post("/login")
        .with_ip([198, 51, 100, 5])
        .form([("email", user.email.as_str()), ("password", "password")])
        .await
        .assert_redirect_to("/")
        .assert_authenticated_as(&user);

    Ok(())
}

/// An email with no account is limited the same way and gets the same messages, so the limit
/// does not tell which emails have accounts.
#[laravel::test]
async fn the_per_email_limit_does_not_reveal_accounts(app: Application) -> laravel::Result<()> {
    for ip in 1..=4 {
        for _ in 0..5 {
            app.post("/login")
                .with_ip([198, 51, 100, ip])
                .form([("email", "nobody@example.com"), ("password", "wrong-password")])
                .await
                .assert_invalid_messages(&[("email", "email or password is not right")]);
        }
    }

    app.post("/login")
        .with_ip([198, 51, 100, 5])
        .form([("email", "Nobody@Example.com"), ("password", "wrong-password")])
        .await
        .assert_invalid_messages(&[("email", "Too many login attempts")]);

    Ok(())
}

/// One network that tries many addresses is slowed down. Signing in does not use the limit up, so many
/// people can start their day behind one office address.
#[laravel::test]
async fn failed_logins_of_one_network_count_together(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let user = User::factory().with_role(TeamRole::Owner).create().await?;
    let attempt = async |ip: [u8; 4], email: &str, password: &str| {
        app.post("/login")
            .with_ip(ip)
            .form([("email", email), ("password", password)])
            .await
    };
    let office = [198, 51, 100, 7];
    for person in 0..30 {
        // One account has 20 tries in an hour.
        if person < 15 {
            attempt(office, user.email.as_str(), "password")
                .await
                .assert_authenticated_as(&user);
        }
        attempt(office, &format!("person-{person}@example.com"), "not-a-real-secret")
            .await
            .assert_invalid_messages(&[("email", "email or password is not right")]);
    }
    attempt(office, "person-31@example.com", "not-a-real-secret")
        .await
        .assert_invalid_messages(&[("email", "Too many login attempts")]);
    attempt([198, 51, 100, 8], "person-31@example.com", "not-a-real-secret")
        .await
        .assert_invalid_messages(&[("email", "email or password is not right")]);
    Ok(())
}

/// A hash from another `BCRYPT_ROUNDS` still works, and the next sign-in replaces it.
#[laravel::test]
async fn a_password_from_other_rounds_gets_a_new_hash(app: Application) -> laravel::Result<()> {
    const OLD: &str = "$2y$06$UXqmWSOfvu93M2yY4Z01q.q0TQKRiD5spnpmtk5oscsbB9Fy7crsa";
    let mut user = User::factory().with_role(TeamRole::Owner).create().await?;
    let email = user.email.clone();
    laravel::db::query!("update users set password = {OLD} where id = {user.id}")
        .update()
        .await?;
    let sign_in = |password: &str| {
        app.post("/login")
            .form([("email", email.as_str()), ("password", password)])
    };

    sign_in("not-a-real-secret").await.assert_invalid(&["email"]);
    user.refresh().await?;
    assert_eq!(user.password.as_str(), OLD);

    sign_in("password").await.assert_authenticated_as(&user);
    user.refresh().await?;
    assert_ne!(user.password.as_str(), OLD);
    assert!(!laravel::hash::needs_rehash(&user.password));
    assert!(laravel::hash::check("password", &user.password).await);
    Ok(())
}

#[laravel::test]
async fn guesses_in_the_same_network_do_not_keep_a_known_browser_out(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let user = User::factory().with_role(TeamRole::Owner).create().await?;
    let sign_in = |password: &str| {
        app.post("/login")
            .form([("email", user.email.as_str()), ("password", password)])
    };
    let known = sign_in("password").await;
    let signed_out = app.post("/logout").with_cookies_from(&known).await;
    for _ in 0..5 {
        sign_in("not-a-real-secret").await.assert_invalid(&["email"]);
    }
    sign_in("password")
        .await
        .assert_invalid_messages(&[("email", "Too many login attempts")]);
    sign_in("password")
        .with_cookies_from(&known)
        .with_cookies_from(&signed_out)
        .await
        .assert_authenticated_as(&user);
    Ok(())
}

/// Somebody else's guesses do not keep out a person whose browser signed in to the account before.
#[laravel::test]
async fn a_browser_that_signed_in_before_has_its_own_limit(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let user = User::factory().with_role(TeamRole::Owner).create().await?;
    let other = User::factory().with_role(TeamRole::Owner).create().await?;
    let sign_in = |email: &str, password: &str| app.post("/login").form([("email", email), ("password", password)]);
    let known = sign_in(&user.email, "password").await;
    let signed_out = app.post("/logout").with_cookies_from(&known).await;
    let of_other = sign_in(&other.email, "password").await;
    let other_out = app.post("/logout").with_cookies_from(&of_other).await;

    for ip in 1..=4 {
        for _ in 0..5 {
            sign_in(&user.email, "not-a-real-secret")
                .with_ip([198, 51, 100, ip])
                .await
                .assert_invalid(&["email"]);
        }
    }
    let refused = [("email", "Too many login attempts")];
    sign_in(&user.email, "password").await.assert_invalid_messages(&refused);
    // An account of one's own is no way around the limit of another one.
    sign_in(&user.email, "password")
        .with_cookies_from(&of_other)
        .with_cookies_from(&other_out)
        .await
        .assert_invalid_messages(&refused);
    sign_in(&user.email, "password")
        .with_cookies_from(&known)
        .with_cookies_from(&signed_out)
        .await
        .assert_authenticated_as(&user);

    // It has a limit too.
    for _ in 0..5 {
        sign_in(&user.email, "not-a-real-secret")
            .with_cookies_from(&known)
            .with_cookies_from(&signed_out)
            .await
            .assert_invalid_messages(&[("email", "email or password is not right")]);
    }
    sign_in(&user.email, "password")
        .with_cookies_from(&known)
        .with_cookies_from(&signed_out)
        .await
        .assert_invalid_messages(&refused);
    Ok(())
}
