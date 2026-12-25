//! The GitHub page: register Sokmo's GitHub App with GitHub's manifest flow, then install it.
//!
//! 1. `show` renders a form that posts the manifest to GitHub, with a random `state` kept in the
//!    session.
//! 2. GitHub sends the owner to `callback` with a one-hour `code`; the state must match.
//! 3. The code is exchanged for the app's ID, private key and secrets, stored encrypted.
//! 4. The owner installs the app on chosen repositories; GitHub sends them to `installed`.

use laravel::db;
use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use serde::{Deserialize, Serialize};
use sokmo_github::{AppManifest, Secret, registration_url};

use crate::models::{AuditLog, GitHubApp, GitHubAppPolicy, User};
use crate::services::github::GitHub;

const SITE_RETURN: &str = "github.new_site";
const INVALID_INSTALL: &str = "This installation link expired or did not start here. Install the app again.";
const INSTALL_STATE: &str = "github.install_state";
const STATE_KEY: &str = "github.manifest_state";

/// How long a manifest `state` stays valid. GitHub's own `code` lasts one hour too.
const STATE_LIFETIME_SECONDS: u64 = 60 * 60;

/// The `state` sent with the manifest form, kept in the session until the callback uses it.
#[derive(Serialize, Deserialize)]
struct ManifestState {
    value: String,
    /// Where the registration started. The person can work in another team when GitHub sends them back.
    team_id: u64,
    expires_at: u64,
}

impl ManifestState {
    fn is_valid(&self) -> bool {
        self.expires_at > now_seconds()
    }
}

fn now_seconds() -> u64 {
    crate::http::handlers::two_factor_challenges::now_seconds()
}

/// Back to the GitHub page with an error toast. The callback and install pages are
/// GitHub's redirects, so "back" would not land anywhere useful.
fn fail(message: impl Into<String>) -> laravel::Result<Redirect> {
    inertia::flash("error", message.into())?;
    Ok(redirect!(show))
}

async fn started_elsewhere(user: &User, team_id: u64) -> laravel::Result<Redirect> {
    let teams = user.teams().joined().get().await?;
    let name = |id: u64| {
        let team = teams.iter().find(|team| team.model.id == id)?;
        Some(team.model.name.as_str())
    };
    let now = name(user.current_team_id).unwrap_or("another team");
    let back = name(team_id)
        .map(|team| format!(" Switch back to {team}, then register the app again."))
        .unwrap_or_default();
    inertia::flash("info", format!("Nothing was changed: you work in {now} now.{back}"))?;
    Ok(redirect!(show))
}

#[laravel::query]
pub struct Organization {
    pub new_site: Option<bool>,
    pub server: Option<laravel::str::Uuid>,
    #[validate(max_length(253))]
    pub domain: Option<String>,
    /// Register the app on this organization instead of the owner's own account.
    #[validate(max_length(39), regex(r"\A[A-Za-z0-9](-?[A-Za-z0-9])*\z"))]
    pub organization: Option<String>,
}

#[laravel::query]
pub struct Callback {
    #[validate(max_length(100))]
    pub code: String,
    #[validate(max_length(100))]
    pub state: String,
}

#[laravel::query]
pub struct Installed {
    pub installation_id: u64,
    #[validate(max_length(100))]
    pub state: Option<String>,
}

#[derive(Serialize)]
struct AppSummary {
    name: String,
    html_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    install_url: Option<String>,
    installed: bool,
}

fn install_url(app: &GitHubApp, session: &Session) -> Option<String> {
    let url = app.install_url()?;
    let state = laravel::str::random(40);
    session.put(INSTALL_STATE, (app.id, now_seconds() + STATE_LIFETIME_SECONDS, &state));
    Some(format!("{url}?state={state}"))
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    Query(query): Query<Organization>,
    session: Session,
) -> laravel::Result<Page> {
    user.authorize(GitHubAppPolicy::manage, ()).await?;

    if query.new_site == Some(true) {
        let mut params = url::form_urlencoded::Serializer::new(String::new());
        if let Some(id) = query.server {
            params.append_pair("server", &id.to_string());
        }
        if let Some(domain) = query.domain {
            params.append_pair("domain", &domain);
        }
        session.put(
            SITE_RETURN,
            (
                user.current_team_id,
                now_seconds() + STATE_LIFETIME_SECONDS,
                params.finish(),
            ),
        );
    }

    let app = GitHubApp::first_where(GitHubApp::team_id.eq(user.current_team_id))
        .await?
        .map(|app| AppSummary {
            install_url: install_url(&app, &session),
            installed: app.installation_id.is_some(),
            name: app.name,
            html_url: app.html_url,
        });

    // Reuse a state that is still valid, so a refresh or a second tab does not expire the form
    // that is already open.
    let state = match session.get::<ManifestState>(STATE_KEY) {
        Some(state) if state.is_valid() && state.team_id == user.current_team_id => state.value,
        _ => {
            let state = ManifestState {
                value: laravel::str::random(40),
                team_id: user.current_team_id,
                expires_at: now_seconds() + STATE_LIFETIME_SECONDS,
            };
            session.put(STATE_KEY, &state);
            state.value
        }
    };
    let register_url = registration_url(query.organization.as_deref(), &state)
        .map_err(|error| laravel::Error::msg(error.to_string()))?;
    let manifest = manifest()?
        .to_json()
        .map_err(|error| laravel::Error::msg(error.to_string()))?;

    let can_manage = user.can(GitHubAppPolicy::manage, ()).await?;

    head::merge(Head::new().title("GitHub"));

    Ok(inertia::render(
        "GitHub/Show",
        props! { app, manifest, register_url, webhook_url => url("/webhooks/github"), can_manage },
    ))
}

pub async fn callback(
    Authenticated(user): Authenticated<User>,
    github: Inject<GitHub>,
    Query(query): Query<Callback>,
    session: Session,
) -> laravel::Result<Redirect> {
    user.authorize(GitHubAppPolicy::manage, ()).await?;

    // The state is used once, and compared in constant time.
    let expected: Option<ManifestState> = session.pull(STATE_KEY);
    let expected = expected
        .filter(ManifestState::is_valid)
        .filter(|expected| Secret::new(expected.value.as_str()) == Secret::new(query.state.as_str()));
    let Some(expected) = expected else {
        return fail("This GitHub link expired or did not start here. Register the app again.");
    };
    if expected.team_id != user.current_team_id {
        return started_elsewhere(&user, expected.team_id).await;
    }

    let credentials = match github.exchange_manifest_code(&query.code).await {
        Ok(credentials) => credentials,
        Err(error) => {
            AuditLog::user(&user, "github.register", "GitHub App", "failed", None).await?;
            return fail(format!(
                "Could not finish the registration: {error}. Check on GitHub whether the new app is there before you register again."
            ));
        }
    };
    let Some(webhook_secret) = &credentials.webhook_secret else {
        return fail(
            "GitHub did not give the secret that Sokmo needs to check its messages. Look at the new app on GitHub before you register again.",
        );
    };

    let app = db::transaction(async |_| {
        let existing = GitHubApp::first_where(GitHubApp::team_id.eq(user.current_team_id)).await?;
        if let Some(existing) = existing {
            existing.delete().await?;
        }
        let app = create!(GitHubApp {
            team_id: user.current_team_id,
            app_id: credentials.id,
            slug: credentials.slug.as_deref(),
            name: &credentials.name,
            client_id: credentials.client_id.as_deref(),
            html_url: &credentials.html_url,
            client_secret: credentials.client_secret.expose(),
            webhook_secret: webhook_secret.expose(),
            private_key: credentials.pem.expose(),
        })
        .await?;

        AuditLog::user(&user, "github.register", &app.name, "succeeded", None).await?;
        Ok(app)
    })
    .await?;
    inertia::flash(
        "success",
        format!("{} is registered. Install it on your repositories.", app.name),
    )?;

    Ok(match install_url(&app, &session) {
        Some(install_url) => Redirect::to(install_url),
        None => redirect!(show),
    })
}

pub async fn installed(
    Authenticated(user): Authenticated<User>,
    Query(query): Query<Installed>,
    session: Session,
) -> laravel::Result<Redirect> {
    user.authorize(GitHubAppPolicy::manage, ()).await?;

    let Some(mut app) = GitHubApp::first_where(GitHubApp::team_id.eq(user.current_team_id)).await? else {
        return fail("Register the GitHub App first.");
    };
    let expected = session.pull::<(u64, u64, String)>(INSTALL_STATE);
    let Some(((id, expires, value), state)) = expected.zip(query.state) else {
        return fail(INVALID_INSTALL);
    };
    // Concurrent callbacks can both read the session before either response saves it.
    if id != app.id
        || expires <= now_seconds()
        || Secret::new(value.as_str()) != Secret::new(state)
        || !laravel::cache::add(&format!("github-install:{value}"), true, 1.hours()).await?
    {
        return fail(INVALID_INSTALL);
    }
    if !GitHub::owns_installation(&app, query.installation_id)
        .await
        .unwrap_or(false)
    {
        return fail("GitHub could not verify this installation for the team’s app. Install it again.");
    }
    update!(app {
        installation_id: Some(query.installation_id)
    })
    .await?;

    AuditLog::user(&user, "github.install", &app.name, "succeeded", None).await?;
    inertia::flash(
        "success",
        "The GitHub App is installed. You can now create a site from the repositories you chose.",
    )?;

    if let Some((team, expiry, params)) = session.pull::<(u64, u64, String)>(SITE_RETURN)
        && team == user.current_team_id
        && expiry > now_seconds()
    {
        return Ok(Redirect::to(if params.is_empty() {
            "/sites/create".into()
        } else {
            format!("/sites/create?{params}")
        }));
    }
    Ok(redirect!(show))
}

fn url(path: &str) -> String {
    format!("{}{path}", laravel::config().app.url.trim_end_matches('/'))
}

fn manifest() -> laravel::Result<AppManifest> {
    let host = url::Url::parse(&laravel::config().app.url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| "panel".to_owned());
    // GitHub App names are unique and at most 34 characters.
    let name: String = format!("Sokmo {host}").chars().take(34).collect();

    Ok(AppManifest::new(
        name,
        url("/"),
        url("/webhooks/github"),
        url("/settings/github/callback"),
    )
    .setup_url(url("/settings/github/installed"), true)
    .description("Deploys this team's Laravel apps to its own servers."))
}
