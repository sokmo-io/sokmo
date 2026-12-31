//! The tabs of a server's page, and what each of them reads.

use std::collections::HashMap;

use laravel::inertia::{self, Props, props};
use laravel::prelude::*;
use serde::{Deserialize, Serialize};

use super::setup;
use crate::actions::database_answers::{StoppedDatabase, unchecked_on};
use crate::actions::server_changes::ServerInstalls;
use crate::actions::server_removal;
use crate::actions::updates::ServerUpdates;
use crate::http::changes::Changes;
use crate::http::checks::AnswerTimes;
use crate::http::daily;
use crate::http::disk::DiskOutlook;
use crate::http::handlers::backups::ServerBackups;
use crate::http::handlers::server_composers::ComposerOfServer;
use crate::http::handlers::server_visitors::ServerVisitors;
use crate::http::handlers::sites::site_rows;
use crate::http::outages::OutageRow;
use crate::http::resources::{MetricsSnapshot, MetricsWeek, ServerMetrics, SiteCard, SiteState};
use crate::http::server_contents::{ServerContents, ServerLists};
use crate::http::server_logs::ServerLogs;
use crate::http::server_security::{self, SecurityReport};
use crate::http::server_tuning::TuningReport;
use crate::models::{Server, ServerProgram, ServerRole, ServerStatus, Site, User};

/// A part of the server page with an address of its own. The page itself is the overview.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerTab {
    #[serde(skip_deserializing)]
    Overview,
    Sites,
    Databases,
    Backups,
    Access,
    Security,
    Updates,
    Tuning,
    Logs,
    Settings,
}

impl ServerTab {
    /// A tab without anything to show has no page.
    pub(super) fn is_there(self, settled: bool, lists: ServerLists) -> bool {
        match self {
            Self::Sites => lists.sites,
            Self::Databases => lists.databases,
            Self::Backups => lists.backups,
            _ => settled,
        }
    }
}

/// The open tab. `None` until the server is set up and its host key is known: then all is one page.
#[derive(Clone, Copy)]
pub(super) struct Open(pub(super) Option<ServerTab>);

impl Open {
    pub(super) fn is(self, tab: ServerTab) -> bool {
        self.0 == Some(tab)
    }

    /// Also when all is one page.
    pub(super) fn shows(self, tab: ServerTab) -> bool {
        self.0.is_none_or(|open| open == tab)
    }

    pub(super) fn title(self, name: &str) -> String {
        match self.0 {
            Some(ServerTab::Sites) => format!("Sites on {name}"),
            Some(ServerTab::Databases) => format!("Databases on {name}"),
            Some(ServerTab::Backups) => format!("Backups of {name}"),
            Some(ServerTab::Access) => format!("Access to {name}"),
            Some(ServerTab::Security) => format!("Security of {name}"),
            Some(ServerTab::Updates) => format!("Updates of {name}"),
            Some(ServerTab::Tuning) => format!("Tuning of {name}"),
            Some(ServerTab::Logs) => format!("Logs of {name}"),
            Some(ServerTab::Settings) => format!("Settings of {name}"),
            Some(ServerTab::Overview) | None => name.to_owned(),
        }
    }
}

/// `latest` is the newest measurement, the same one that the bars beside the tabs show.
pub(super) async fn overview(
    server: &Server,
    open: Open,
    latest: Option<MetricsSnapshot>,
    request: &Request,
) -> laravel::Result<Props> {
    let (id, team_id) = (server.id, server.team_id);
    let shown = open.shows(ServerTab::Overview);
    let mut found = props! {
        outage => if shown { OutageRow::for_server(team_id, id).await? } else { None },
    };
    if let Some(latest) = latest.filter(|_| shown) {
        found.insert("metrics", ServerMetrics::with(latest, id).await?);
        found.insert(
            "metrics_week",
            inertia::optional(async move || MetricsWeek::load(id).await),
        );
    }
    if open.is(ServerTab::Overview) {
        let carrier = server.clone();
        found.insert(
            "contents",
            inertia::lazy(async move || ServerContents::of(&carrier).await),
        );
        if server.role != ServerRole::Database {
            let now = daily::local_now(request);
            found.insert(
                "answer_times",
                inertia::lazy(async move || AnswerTimes::of(team_id, None, Some(id)).await),
            );
            found.insert(
                "deploys_per_day",
                inertia::lazy(async move || daily::deploys_per_day(team_id, None, Some(id), &now).await),
            );
        }
    }
    Ok(found)
}

/// Every tab counts its sites: the overview has cards, the others names and states. The tab of the sites has the
/// same rows as the list of all sites, and as there a poll gets only what changed.
pub(super) async fn sites(server: &Server, open: Open, request: &Request) -> laravel::Result<Props> {
    let sites = Site::query().filter(Site::server_id.eq(server.id));
    if !open.is(ServerTab::Sites) {
        return Ok(if open.shows(ServerTab::Overview) {
            props! { sites => inertia::lazy(async move || SiteCard::list(sites).await) }
        } else {
            props! { sites => inertia::lazy(async move || SiteState::list(sites).await) }
        });
    }
    let changes = Changes::asked_by(request);
    let here = HashMap::from([(server.id, server.clone())]);
    let changed = changes.of(server.team_id, sites.clone()).await?;
    let changed = changed.order_by(Site::domain).get().await?;
    let total = if changes.is_partial() {
        sites.count().await?
    } else {
        changed.len() as u64
    };
    let rows = site_rows(changed, &here).await?;
    Ok(props! {
        sites => changes.prop(rows),
        sites_total => total,
        read_at => changes.read_at,
    })
}

/// What waits for an update is said on every tab. The rest is on its own.
pub(super) async fn updates(server: &Server, open: Open, latest: Option<&MetricsSnapshot>) -> laravel::Result<Props> {
    let id = server.id;
    let shown = open.is(ServerTab::Updates);
    let mut found = props! {
        stopped => StoppedDatabase::on(id).await?,
        unchecked_databases => unchecked_on(id).await?,
        composer => inertia::lazy(async move || {
            if !shown {
                return Ok(None);
            }
            ComposerOfServer::load(id).await
        }),
    };
    if server.known_status() == ServerStatus::Ready {
        if let Some(disk) = DiskOutlook::for_server(id).await? {
            found.insert("disk", disk);
        }
        found.insert("updates", Box::pin(ServerUpdates::for_server(server)).await?);
    }
    if shown {
        found.insert("installs", Box::pin(ServerInstalls::for_server(server)).await?);
        if let Some(latest) = latest {
            found.insert("snapshot", latest);
        }
    }
    Ok(found)
}

pub(super) async fn settings(server: &Server, open: Open, can_manage: bool) -> laravel::Result<Props> {
    if !open.shows(ServerTab::Settings) {
        return Ok(Props::new());
    }
    Ok(props! {
        steps => setup::steps(server, can_manage).await?,
        visitors => ServerVisitors::of(server).await?,
        logins_elsewhere => server_removal::logins_elsewhere(server).await?,
    })
}

/// The tabs that are one report each. Every tab says how many things there are to look at for the security.
pub(super) async fn reports(
    user: &User,
    server: &Server,
    open: Open,
    programs: &[ServerProgram],
    can_manage: bool,
) -> laravel::Result<Props> {
    let mut found = Props::new();
    if open.is(ServerTab::Security) {
        let security = Box::pin(SecurityReport::of(server, can_manage)).await?;
        found.insert("security_count", security.known_count());
        found.insert("security", security);
        return Ok(found);
    }
    let count = if server.settled() {
        server_security::count_of(server).await?
    } else {
        None
    };
    found.insert("security_count", count);
    match open.0 {
        Some(ServerTab::Backups) => {
            found.insert("backups", Box::pin(ServerBackups::of(user, server)).await?);
        }
        Some(ServerTab::Tuning) => {
            found.insert("tuning", Box::pin(TuningReport::of(server)).await?);
        }
        Some(ServerTab::Logs) => {
            found.insert("logs", ServerLogs::of(server, programs).await?);
        }
        _ => {}
    }
    Ok(found)
}
