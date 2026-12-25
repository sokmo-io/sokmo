use std::net::IpAddr;

use laravel::auth::{Access, policy};
use laravel::db::Json;
use laravel::model::{BelongsTo, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::{Team, TeamRole, User, team_access};

/// A public page with the state of some of the team's sites, at `/status/{slug}`.
#[model(route_key = "public_id")]
pub struct StatusPage {
    pub id: u64,
    #[default]
    pub public_id: Uuid,
    pub team_id: u64,
    /// The title visitors see. The team's own name is never public.
    pub name: String,
    pub slug: String,
    #[default]
    pub published: bool,
    /// Whether search engines may list the page.
    #[default]
    pub indexable: bool,
    #[default]
    pub layout: PageLayout,
    #[default]
    pub theme: PageTheme,
    /// The owner's colour as `#rrggbb`. States keep their own colours.
    pub accent: Option<String>,
    /// Plain text under the title.
    pub intro: Option<String>,
    /// The first one is the button.
    #[default]
    pub links: Json<Vec<PageLink>>,
    #[default]
    pub show_bars: bool,
    #[default]
    pub show_uptime: bool,
    /// An open incident shows even when this is off.
    #[default]
    pub show_past_incidents: bool,
    /// The page's own domain. It serves this page and nothing else.
    pub domain: Option<String>,
    #[default]
    pub domain_state: DomainState,
    /// Where the domain pointed at the last check.
    #[default]
    pub domain_addresses: Json<Vec<IpAddr>>,
    pub domain_set_at: Option<Timestamp>,
    pub domain_checked_at: Option<Timestamp>,
    /// Since when a certificate can be made: the record is right and the page is public.
    pub domain_https_since: Option<Timestamp>,
    /// Since when the page answers at `https://<domain>`. Visitors go there from then on.
    pub domain_live_at: Option<Timestamp>,
    /// Since when the DNS gives no answer.
    pub domain_unanswered_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub team: BelongsTo<Team>,
}

impl StatusPage {
    /// Nobody guesses 12 random letters and digits.
    pub fn random_slug() -> String {
        laravel::str::random(12).to_lowercase()
    }

    /// The page's own address, once visitors can use it.
    pub fn own_address(&self) -> Option<String> {
        let domain = self.domain.as_deref()?;
        (self.published && self.domain_live_at.is_some()).then(|| format!("https://{domain}"))
    }
}

/// What the panel saw when it last looked up a page's domain.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum DomainState {
    /// Not looked up yet.
    #[default]
    Waiting,
    /// There is no record.
    Missing,
    /// The record names another address.
    Elsewhere,
    /// The record names a proxy that passes visitors on to this panel.
    Proxied,
    /// The record names this panel.
    Ready,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum PageLayout {
    /// One column, two lines a site.
    #[default]
    Classic,
    /// A table, one line a site.
    Compact,
    /// A grid.
    Cards,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum PageTheme {
    /// What the visitor's device uses.
    #[default]
    System,
    Light,
    Dark,
}

#[laravel::input]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PageLink {
    #[validate(required, max_length(30))]
    pub label: String,
    #[validate(required, max_length(500), label = "address")]
    pub url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ImageKind {
    Logo,
    LogoDark,
    Icon,
}

/// A picture of the brand, always a PNG that Sokmo made itself.
#[model]
pub struct StatusPageImage {
    pub id: u64,
    pub status_page_id: u64,
    pub kind: ImageKind,
    #[serde(skip)]
    pub bytes: Vec<u8>,
    /// The start of the SHA-256 of the bytes, which is also its public address.
    pub version: String,
    pub width: i32,
    pub height: i32,
    /// Whether it can be seen on a light page.
    pub clear_on_light: bool,
    pub clear_on_dark: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// An image without its bytes, for the pages that only link it.
#[model(table = "status_page_images")]
pub struct ImageVersion {
    #[key]
    pub id: u64,
    pub status_page_id: u64,
    pub kind: ImageKind,
    pub version: String,
    pub width: i32,
    pub height: i32,
    pub clear_on_light: bool,
    pub clear_on_dark: bool,
}

#[model]
pub struct StatusPageSite {
    pub id: u64,
    pub status_page_id: u64,
    pub site_id: u64,
    pub public_name: String,
    #[default]
    pub show_domain: bool,
    /// Sites next to each other with the same name are one group.
    pub group_name: Option<String>,
    pub position: i32,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

pub struct StatusPagePolicy;

#[policy]
impl StatusPagePolicy {
    pub async fn view_any(user: &User) -> laravel::Result<Access> {
        team_access(user, user.current_team_id, TeamRole::can_view).await
    }

    pub async fn view(user: &User, page: &StatusPage) -> laravel::Result<Access> {
        team_access(user, page.team_id, TeamRole::can_view).await
    }

    /// Owners and admins decide what the public sees.
    pub async fn create(user: &User) -> laravel::Result<Access> {
        team_access(user, user.current_team_id, TeamRole::can_manage).await
    }

    pub async fn update(user: &User, page: &StatusPage) -> laravel::Result<Access> {
        team_access(user, page.team_id, TeamRole::can_manage).await
    }

    pub async fn open_incident(user: &User, page: &StatusPage) -> laravel::Result<Access> {
        team_access(user, page.team_id, TeamRole::can_deploy).await
    }
}
