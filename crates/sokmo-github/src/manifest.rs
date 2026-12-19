//! The GitHub App manifest flow: register Sokmo's app from the panel without pasting anything.
//!
//! 1. The panel renders a form that POSTs one field, `manifest` (the JSON from [`AppManifest::to_json`]), to
//!    [`registration_url`], with an unguessable `state`.
//! 2. GitHub sends the owner back to `redirect_url` with `?code=...&state=...`. Check `state`.
//! 3. Within one hour, exchange the code with [`crate::GitHubClient::exchange_manifest_code`] for the app's ID,
//!    private key and webhook secret.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::Error;
use crate::secret::Secret;

/// The webhook part of the manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HookAttributes {
    /// Where GitHub sends webhook deliveries.
    pub url: String,
    /// Whether deliveries are on.
    pub active: bool,
}

/// A GitHub App manifest.
///
/// [`AppManifest::new`] fills in what Sokmo needs: read access to contents, actions and metadata, and the `push` and
/// `workflow_run` events. The app is private (`public: false`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppManifest {
    /// The app name; must be unique on GitHub.
    pub name: String,
    /// The app's homepage (the panel URL).
    pub url: String,
    /// The webhook settings.
    pub hook_attributes: HookAttributes,
    /// Where GitHub sends the owner after registration, with the temporary `code`.
    pub redirect_url: String,
    /// Where GitHub sends the owner after installing the app, with `installation_id` and `setup_action`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup_url: Option<String>,
    /// Also send the owner to `setup_url` after they change an installation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup_on_update: Option<bool>,
    /// A description shown on GitHub.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Whether other accounts can install the app.
    pub public: bool,
    /// The webhook events the app subscribes to.
    pub default_events: Vec<String>,
    /// Permission name to access level (`read` or `write`).
    pub default_permissions: BTreeMap<String, String>,
}

impl AppManifest {
    /// Builds Sokmo's manifest.
    ///
    /// `panel_url` is the app homepage, `webhook_url` receives deliveries and `redirect_url` receives the code.
    pub fn new(
        name: impl Into<String>,
        panel_url: impl Into<String>,
        webhook_url: impl Into<String>,
        redirect_url: impl Into<String>,
    ) -> Self {
        let default_permissions = [("actions", "read"), ("contents", "read"), ("metadata", "read")]
            .into_iter()
            .map(|(name, level)| (name.to_owned(), level.to_owned()))
            .collect();

        Self {
            name: name.into(),
            url: panel_url.into(),
            hook_attributes: HookAttributes {
                url: webhook_url.into(),
                active: true,
            },
            redirect_url: redirect_url.into(),
            setup_url: None,
            setup_on_update: None,
            description: None,
            public: false,
            default_events: vec!["push".to_owned(), "workflow_run".to_owned()],
            default_permissions,
        }
    }

    /// Sets the post-installation URL. GitHub adds `installation_id` and `setup_action` to it.
    #[must_use]
    pub fn setup_url(mut self, url: impl Into<String>, on_update: bool) -> Self {
        self.setup_url = Some(url.into());
        self.setup_on_update = Some(on_update);
        self
    }

    /// Sets the description.
    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// The JSON string for the form's `manifest` field.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Encode`] if serialization fails.
    pub fn to_json(&self) -> Result<String, Error> {
        serde_json::to_string(self).map_err(Error::Encode)
    }
}

/// The URL the registration form POSTs to, with `state` in the query string.
///
/// `organization` is `None` to register the app on the signed-in user's account.
///
/// # Errors
///
/// Returns [`Error::InvalidOrganization`] when the organization login has characters GitHub does not allow.
pub fn registration_url(organization: Option<&str>, state: &str) -> Result<String, Error> {
    let mut url = Url::parse("https://github.com/").map_err(|_| Error::InvalidOrganization(String::new()))?;
    {
        let mut segments = url
            .path_segments_mut()
            .map_err(|()| Error::InvalidOrganization(String::new()))?;
        match organization {
            Some(org) => {
                if !is_valid_login(org) {
                    return Err(Error::InvalidOrganization(org.to_owned()));
                }
                segments.extend(["organizations", org, "settings", "apps", "new"]);
            }
            None => {
                segments.extend(["settings", "apps", "new"]);
            }
        }
    }
    url.query_pairs_mut().append_pair("state", state);

    Ok(url.into())
}

/// GitHub logins: letters, digits and single hyphens, not starting or ending with a hyphen, at most 39 characters.
pub(crate) fn is_valid_login(login: &str) -> bool {
    !login.is_empty()
        && login.len() <= 39
        && !login.starts_with('-')
        && !login.ends_with('-')
        && login.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// The app credentials returned by the manifest code exchange. Store `pem`, `webhook_secret` and `client_secret`
/// encrypted. `Debug` prints the secrets as `[redacted]`.
#[derive(Debug, Clone, Deserialize)]
pub struct AppCredentials {
    /// The app ID.
    pub id: u64,
    /// The app slug, used in `https://github.com/apps/<slug>/installations/new`.
    #[serde(default)]
    pub slug: Option<String>,
    /// The app name.
    pub name: String,
    /// The client ID; the recommended JWT issuer.
    #[serde(default)]
    pub client_id: Option<String>,
    /// The OAuth client secret.
    pub client_secret: Secret,
    /// The webhook secret, used to verify `X-Hub-Signature-256`.
    pub webhook_secret: Option<Secret>,
    /// The app's RSA private key in PEM form, used to sign app JWTs.
    pub pem: Secret,
    /// The app's page on github.com.
    pub html_url: String,
}

impl AppCredentials {
    /// The issuer for app JWTs: the client ID when GitHub returned one (recommended), otherwise the app ID.
    pub fn jwt_issuer(&self) -> String {
        self.client_id.clone().unwrap_or_else(|| self.id.to_string())
    }

    /// The page where the owner installs the app on chosen repositories.
    pub fn install_url(&self) -> Option<String> {
        self.slug
            .as_ref()
            .map(|slug| format!("https://github.com/apps/{slug}/installations/new"))
    }
}
