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
    /// `update`: the person changed the repositories on GitHub.
    #[validate(max_length(20))]
    pub setup_action: Option<String>,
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
    // The page asks again for what GitHub says, so a link that is on it already has to stay good.
    let state = session
        .get::<(u64, u64, String)>(INSTALL_STATE)
        .filter(|(id, expires, _)| *id == app.id && *expires > now_seconds())
        .map_or_else(|| laravel::str::random(40), |(_, _, state)| state);
    session.put(INSTALL_STATE, (app.id, now_seconds() + STATE_LIFETIME_SECONDS, &state));
    Some(format!("{url}?state={state}"))
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    github: Inject<GitHub>,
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

    let found = GitHubApp::first_where(GitHubApp::team_id.eq(user.current_team_id)).await?;
    let app = found.as_ref().map(|app| AppSummary {
        install_url: install_url(app, &session),
        installed: app.installation_id.is_some(),
        name: app.name.clone(),
        html_url: app.html_url.clone(),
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
    let manifest = manifest()
        .await?
        .to_json()
        .map_err(|error| laravel::Error::msg(error.to_string()))?;

    let can_manage = user.can(GitHubAppPolicy::manage, ()).await?;

    head::merge(Head::new().title("GitHub"));
    let hooks = github.clone();

    Ok(inertia::render(
        "GitHub/Show",
        props! {
            app, manifest, register_url, webhook_url => GitHub::webhook_url(), can_manage,
            organization => query.organization,
            if let Some(found) = found {
                pushes => {
                    let app = found.clone();
                    inertia::defer(async move || Ok::<_, laravel::Error>(hooks.pushes(&app).await)).group("pushes")
                },
                github => inertia::defer(async move || Ok::<_, laravel::Error>(github.connection(&found).await)),
            }
        },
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
    // GitHub also sends somebody here who changed the repositories from a page of GitHub. Nothing is new then.
    if query.state.is_none()
        && query.setup_action.as_deref() == Some("update")
        && app.installation_id == Some(query.installation_id)
    {
        return Ok(redirect!(show));
    }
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

/// The most characters that GitHub allows in the name of an app.
const LONGEST_NAME: usize = 34;

fn up_to_a_word(host: &str, most: usize) -> String {
    let mut name = format!("Sokmo {host}");
    while name.len() > most {
        let end = name.rfind(['.', '-']).unwrap_or(0);
        // One very long word has no better place.
        name.truncate(if end > "Sokmo ".len() { end } else { most });
    }
    name.trim_end_matches(['.', '-']).to_owned()
}

/// A name for the app that ends at a whole word. Names are unique on GitHub, and an app that was registered before
/// can still be there, so the next one gets a higher number.
fn app_name(host: &str, registered: &[String]) -> String {
    // The address that a panel without a domain of its own gets.
    let host = host.strip_suffix(".sslip.io").unwrap_or(host);
    let whole = up_to_a_word(host, LONGEST_NAME);
    if !registered.contains(&whole) {
        return whole;
    }
    // Room for a number.
    let name = &*up_to_a_word(host, LONGEST_NAME - 4);
    let last = registered.iter().filter_map(|other| {
        let rest = other.strip_prefix(name)?;
        if rest.is_empty() {
            Some(1)
        } else {
            rest.strip_prefix(' ')?.parse::<u8>().ok()
        }
    });
    match last.max() {
        Some(number) if number < 99 => format!("{name} {}", number + 1),
        Some(_) => format!("{name} {}", laravel::str::random(3)),
        None => name.to_owned(),
    }
}

async fn manifest() -> laravel::Result<AppManifest> {
    let host = url::Url::parse(&laravel::config().app.url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| "panel".to_owned());
    let name = app_name(&host, &GitHubApp::query().pluck(GitHubApp::name).await?);

    Ok(
        AppManifest::new(name, url("/"), GitHub::webhook_url(), url("/settings/github/callback"))
            .setup_url(url("/settings/github/installed"), true)
            .description("Deploys this team's Laravel apps to its own servers."),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_of_the_app_ends_at_a_whole_word_and_is_new() {
        for (host, name) in [
            ("panel.acme.com", "Sokmo panel.acme.com"),
            ("localhost", "Sokmo localhost"),
            ("internationaltechnologies.io", "Sokmo internationaltechnologies.io"),
            ("panel-203-0-113-10.sslip.io", "Sokmo panel-203-0-113-10"),
            ("panel-203-0-113-100.sslip.io", "Sokmo panel-203-0-113-100"),
            (
                "deploys.internal.acme-logistics.example.com",
                "Sokmo deploys.internal.acme",
            ),
            ("panel.north-america-logistics.com", "Sokmo panel.north-america"),
            (
                "a-very-long-name-for-one-single-panel.example",
                "Sokmo a-very-long-name-for-one",
            ),
            (
                "averyveryveryverylongnamewithoutanyend",
                "Sokmo averyveryveryverylongnamewit",
            ),
        ] {
            assert_eq!(app_name(host, &[]), name);
        }
        let names = |all: &[&str]| all.iter().map(|&name| name.to_owned()).collect::<Vec<_>>();
        for (registered, name) in [
            (names(&["Sokmo panel.acme.com"]), "Sokmo panel.acme.com 2"),
            (
                names(&["Sokmo panel.acme.com", "Sokmo panel.acme.com 2"]),
                "Sokmo panel.acme.com 3",
            ),
            (
                names(&["Sokmo panel.acme.com 9", "Sokmo panel.acme.com"]),
                "Sokmo panel.acme.com 10",
            ),
            (
                names(&["My own name", "Sokmo panel.acme.com.my"]),
                "Sokmo panel.acme.com",
            ),
        ] {
            assert_eq!(app_name("panel.acme.com", &registered), name);
        }
        assert!(
            app_name(
                "panel-203-0-113-100.sslip.io",
                &names(&["Sokmo panel-203-0-113-100 99"])
            )
            .len()
                <= LONGEST_NAME
        );
    }
}
