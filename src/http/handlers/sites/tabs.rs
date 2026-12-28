use laravel::prelude::*;
use laravel::str::Uuid;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::actions::site_protection;
use crate::models::{Runtime, Server, Site};

/// A part of the site page with an address of its own. The page itself is the overview.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SiteTab {
    #[serde(skip_deserializing)]
    Overview,
    Deployments,
    Logs,
    Environment,
    Database,
    Backups,
    Queue,
    Php,
    Redis,
    Protection,
    Settings,
    /// A page of the settings. Only a Laravel PHP site has it.
    Build,
}

impl SiteTab {
    pub(super) async fn check(self, site: &Site) -> laravel::Result<()> {
        if matches!(self, SiteTab::Php | SiteTab::Build) && site.runtime != Runtime::Php {
            return Err(laravel::abort(404));
        }
        if matches!(self, SiteTab::Protection) {
            let server = Server::find_or_fail(site.server_id).await?;
            site_protection::shown_mode(site, &server).or_abort(404)?;
        }
        Ok(())
    }

    pub(super) fn title(self, site: &str) -> String {
        let part = match self {
            Self::Overview => return site.to_owned(),
            Self::Deployments => "Deployments",
            Self::Logs => "Logs",
            Self::Environment => "Environment",
            Self::Database => "Database",
            Self::Backups => "Backups",
            Self::Queue => "Queue",
            Self::Php => "PHP",
            Self::Redis => "Redis",
            Self::Protection => "Protection",
            Self::Settings => "Settings",
            Self::Build => "Build",
        };
        format!("{part} of {site}")
    }
}

#[derive(Deserialize)]
pub struct SiteAddress {
    pub(super) site: String,
    pub(super) tab: Option<SiteTab>,
}

/// Where a link from before the tabs had addresses goes: `?tab=logs&source=web` is `/logs?source=web`.
pub(super) fn moved(site: Uuid, request: &Request) -> Option<Redirect> {
    let mut query: Vec<(String, String)> = url::form_urlencoded::parse(request.uri().query()?.as_bytes())
        .into_owned()
        .collect();
    let at = query.iter().position(|(name, _)| name == "tab")?;
    let (_, tab) = query.remove(at);
    let known = serde_json::from_value::<SiteTab>(json!(tab)).is_ok();
    let mut to = format!("/sites/{site}");
    if known {
        to.push('/');
        to.push_str(&tab);
    }
    if !query.is_empty() {
        let query = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(query)
            .finish();
        to.push('?');
        to.push_str(&query);
    }
    Some(Redirect::to(to))
}
