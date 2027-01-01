//! What an entry is about, and the page of the panel it leads to.

use std::collections::HashMap;

use laravel::db::{self, col};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::Value;

use crate::http::handlers::{
    agents, deployments, github_settings, notification_settings, servers, sites, status_pages, storage_connections,
};
use crate::models::{AuditLog, Deployment, GitHubApp, ServerKey};

/// What an audit entry is about. `target_type` is known from the action; `target_id` once the
/// record is found (or the entry names it); `target_url` only while it exists in the team.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct AuditTarget {
    /// `deployment`, `site`, `server`, `token`, `notification_channel`, `status_page`, `github_app`, `team` or `user`.
    pub target_type: Option<&'static str>,
    /// The target's public ID, for a site, server, deployment or token that still exists.
    pub target_id: Option<Uuid>,
    /// A path in the panel, such as `/deployments/0193f2a1-…`.
    pub target_url: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetKind {
    Deployment,
    Site,
    /// The site's environment page.
    Environment,
    Server,
    Token,
    Channel,
    Storage,
    StatusPage,
    GitHubApp,
    Team,
    User,
}

/// How an entry names its target: by id (in its meta) or by the name in `target`.
enum TargetKey {
    Id(u64),
    PublicId(Uuid),
    Name(String, Timestamp),
    Unnamed,
}

impl TargetKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Deployment => "deployment",
            Self::Site | Self::Environment => "site",
            Self::Server => "server",
            Self::Token => "token",
            Self::Channel => "notification_channel",
            Self::Storage => "storage_connection",
            Self::StatusPage => "status_page",
            Self::GitHubApp => "github_app",
            Self::Team => "team",
            Self::User => "user",
        }
    }
}

impl AuditTarget {
    /// Every entry's target, in order. The lookups are one query per kind of target, however many
    /// entries there are, and only within `team_id`.
    pub async fn resolve(team_id: u64, entries: &[AuditLog]) -> laravel::Result<Vec<AuditTarget>> {
        let wanted: Vec<Option<(TargetKind, TargetKey)>> = entries.iter().map(target_of).collect();
        let records = Records::load(team_id, &wanted).await?;

        let mut resolved = Vec::with_capacity(wanted.len());
        for want in wanted {
            let Some((kind, key)) = want else {
                resolved.push(AuditTarget::default());
                continue;
            };
            let found = records.find(kind, &key);
            let target_url = match found {
                Some(public_id) => url_for(kind, public_id)?,
                None => None,
            };
            resolved.push(AuditTarget {
                target_type: Some(kind.as_str()),
                target_id: found.flatten(),
                target_url,
            });
        }
        Self::link_to_sites(team_id, entries, &mut resolved).await?;

        Ok(resolved)
    }

    /// An old deploy whose record is gone still leads to the site it names.
    async fn link_to_sites(team_id: u64, entries: &[AuditLog], resolved: &mut [Self]) -> laravel::Result<()> {
        let unlinked: Vec<_> = entries
            .iter()
            .zip(resolved)
            .filter(|(entry, target)| target.target_url.is_none() && is_about_a_site(entry))
            .collect();
        if unlinked.is_empty() {
            return Ok(());
        }
        let domains: Vec<&str> = unlinked.iter().map(|(entry, _)| entry.target.as_str()).collect();
        // Only these columns: a site whose environment nobody can read any more still has a page.
        let team = i64::try_from(team_id).unwrap_or(i64::MAX);
        let sites: Vec<(String, Uuid)> = db::table("sites")
            .select(["domain", "public_id"])
            .filter(col("team_id").eq(team) & col("domain").is_in(domains))
            .get()
            .await?;
        let sites: HashMap<String, Uuid> = sites.into_iter().collect();
        for (entry, target) in unlinked {
            if let Some(site) = sites.get(&entry.target) {
                target.target_url = url_for(TargetKind::Site, Some(*site))?;
            }
        }
        Ok(())
    }
}

/// The records of a team that some entries are about. Only the kinds they name are asked for.
#[derive(Default)]
struct Records {
    deployments: HashMap<u64, Uuid>,
    sites: Names,
    servers: Servers,
    tokens: Names,
    channels: Names,
    storage: Names,
    status_pages: Names,
    has_github_app: bool,
}

impl Records {
    async fn load(team_id: u64, wanted: &[Option<(TargetKind, TargetKey)>]) -> laravel::Result<Self> {
        let named = |kinds: &[TargetKind]| {
            let mut wanted = wanted.iter().flatten();
            wanted.any(|(kind, key)| kinds.contains(kind) && !matches!(key, TargetKey::Unnamed))
        };
        let mut records = Self::default();

        let deployments: Vec<u64> = wanted
            .iter()
            .flatten()
            .filter_map(|(kind, key)| match (kind, key) {
                (TargetKind::Deployment, TargetKey::Id(id)) => Some(*id),
                _ => None,
            })
            .collect();
        if !deployments.is_empty() {
            records.deployments = Deployment::query()
                .filter(Deployment::team_id.eq(team_id) & Deployment::id.is_in(deployments))
                .get()
                .await?
                .into_iter()
                .map(|deployment| (deployment.id, deployment.public_id))
                .collect();
        }
        if named(&[TargetKind::Site, TargetKind::Environment]) {
            records.sites = Names::of_sites(team_id).await?;
        }
        if named(&[TargetKind::Server]) {
            records.servers = Servers::of(team_id).await?;
        }
        if named(&[TargetKind::Token]) {
            records.tokens = Names::of("access_tokens", "name", team_id, true).await?;
        }
        if named(&[TargetKind::Channel]) {
            records.channels = Names::of("notification_channels", "name", team_id, false).await?;
        }
        if named(&[TargetKind::Storage]) {
            records.storage = Names::of("storage_connections", "name", team_id, false).await?;
        }
        if named(&[TargetKind::StatusPage]) {
            records.status_pages = Names::of("status_pages", "name", team_id, true).await?;
        }
        if wanted.iter().flatten().any(|(kind, _)| *kind == TargetKind::GitHubApp) {
            records.has_github_app = GitHubApp::query()
                .filter(GitHubApp::team_id.eq(team_id))
                .order_by(GitHubApp::id.desc())
                .value(GitHubApp::id)
                .await?
                .is_some();
        }

        Ok(records)
    }

    /// The target's public ID, or `Some(None)` for a kind without one: a notification channel or
    /// the GitHub App has a page but no ID in its URL. `None` when the team has no such record.
    fn find(&self, kind: TargetKind, key: &TargetKey) -> Option<Option<Uuid>> {
        match kind {
            TargetKind::Deployment => match key {
                TargetKey::Id(id) => self.deployments.get(id).copied().map(Some),
                _ => None,
            },
            TargetKind::Site | TargetKind::Environment => self.sites.find(key),
            TargetKind::Server => self.servers.find(key).map(Some),
            TargetKind::Token => self.tokens.find(key),
            TargetKind::Channel => self.channels.find(key),
            TargetKind::Storage => self.storage.find(key),
            TargetKind::StatusPage => self.status_pages.find(key),
            TargetKind::GitHubApp => self.has_github_app.then_some(None),
            TargetKind::Team | TargetKind::User => None,
        }
    }
}

/// A repeated name cannot identify a server. A unique one can only identify it from its creation on.
#[derive(Default)]
struct Servers {
    public_ids: HashMap<u64, Uuid>,
    by_name: HashMap<String, Option<(Timestamp, Uuid)>>,
}

impl Servers {
    async fn of(team_id: u64) -> laravel::Result<Self> {
        let team = i64::try_from(team_id).unwrap_or(i64::MAX);
        let rows: Vec<(i64, String, Uuid, Timestamp)> = db::table("servers")
            .select(["id", "name", "public_id", "created_at"])
            .filter(col("team_id").eq(team))
            .get()
            .await?;
        let mut servers = Self::default();
        for (id, name, public_id, created_at) in rows {
            if let Ok(id) = u64::try_from(id) {
                servers.add(id, name, public_id, created_at);
            }
        }
        Ok(servers)
    }

    fn add(&mut self, id: u64, name: String, public_id: Uuid, created_at: Timestamp) {
        self.public_ids.insert(id, public_id);
        self.by_name
            .entry(name)
            .and_modify(|found| *found = None)
            .or_insert(Some((created_at, public_id)));
    }

    fn find(&self, key: &TargetKey) -> Option<Uuid> {
        match key {
            TargetKey::Id(id) => self.public_ids.get(id).copied(),
            TargetKey::PublicId(id) => self.public_ids.values().find(|found| *found == id).copied(),
            TargetKey::Name(name, at) => {
                let (created_at, public_id) = self.by_name.get(name)?.as_ref()?;
                (created_at <= at).then_some(*public_id)
            }
            TargetKey::Unnamed => None,
        }
    }
}

/// A team's records of one table, by id and by name, from one query, with each one's public ID
/// when the table has them (notification channels do not).
#[derive(Default)]
struct Names {
    public_ids: HashMap<u64, Option<Uuid>>,
    by_name: HashMap<String, u64>,
}

impl Names {
    async fn of(
        table: &'static str,
        name_column: &'static str,
        team_id: u64,
        with_public_id: bool,
    ) -> laravel::Result<Self> {
        let team = i64::try_from(team_id).unwrap_or(i64::MAX);
        let mut names = Self::default();
        let mut add = |id: i64, name: String, public_id: Option<Uuid>| {
            if let Ok(id) = u64::try_from(id) {
                names.public_ids.insert(id, public_id);
                names.by_name.insert(name, id);
            }
        };

        // A name used twice finds the newest record.
        if with_public_id {
            let rows: Vec<(i64, String, Uuid)> = db::table(table)
                .select(["id", name_column, "public_id"])
                .filter(col("team_id").eq(team))
                .order_by("id")
                .get()
                .await?;
            for (id, name, public_id) in rows {
                add(id, name, Some(public_id));
            }
        } else {
            let rows: Vec<(i64, String)> = db::table(table)
                .select(["id", name_column])
                .filter(col("team_id").eq(team))
                .order_by("id")
                .get()
                .await?;
            for (id, name) in rows {
                add(id, name, None);
            }
        }

        Ok(names)
    }

    /// Sites by their domain, and by the ones that were their main domain before.
    async fn of_sites(team_id: u64) -> laravel::Result<Self> {
        let mut names = Self::of("sites", "domain", team_id, true).await?;
        let team = i64::try_from(team_id).unwrap_or(i64::MAX);
        let earlier: Vec<(i64, String)> = db::query!(
            "SELECT DISTINCT ON (changes.from_domain) changes.site_id, changes.from_domain
             FROM site_domain_changes AS changes JOIN sites ON sites.id = changes.site_id
             WHERE sites.team_id = {team} AND changes.state = 'done'
             ORDER BY changes.from_domain, changes.id DESC"
        )
        .select_as()
        .await?;
        for (id, name) in earlier {
            names.by_name.entry(name).or_insert(id.cast_unsigned());
        }
        Ok(names)
    }

    /// The record's public ID (`Some(None)` when its table has none), or `None` when the team has
    /// no such record.
    fn find(&self, key: &TargetKey) -> Option<Option<Uuid>> {
        let id = match key {
            TargetKey::Id(id) => *id,
            TargetKey::PublicId(id) => return self.public_ids.values().find(|found| **found == Some(*id)).copied(),
            TargetKey::Name(name, _) => *self.by_name.get(name)?,
            TargetKey::Unnamed => return None,
        };
        self.public_ids.get(&id).copied()
    }
}

/// What an entry is about, from its action and meta. Agents' entries name their site or server
/// as `site:<id>` in `meta.target`; deploys and rollbacks carry `meta.deployment_id`.
fn target_of(entry: &AuditLog) -> Option<(TargetKind, TargetKey)> {
    let meta = entry.meta.as_ref();
    let named = || TargetKey::Name(entry.target.clone(), entry.created_at);

    let tagged = meta
        .and_then(|meta| meta.get("target"))
        .and_then(Value::as_str)
        .and_then(|target| target.split_once(':'))
        .and_then(|(kind, id)| {
            let id = id.parse::<u64>().ok()?;
            match kind {
                "site" => Some((TargetKind::Site, TargetKey::Id(id))),
                "server" => Some((TargetKind::Server, TargetKey::Id(id))),
                _ => None,
            }
        });
    if tagged.is_some() {
        return tagged;
    }

    let action = entry.action.as_str();
    let kind = match action {
        "deploy" | "rollback" => {
            if let Some(id) = meta.and_then(|meta| meta.get("deployment_id")).and_then(Value::as_u64) {
                return Some((TargetKind::Deployment, TargetKey::Id(id)));
            }
            TargetKind::Site
        }
        "env.update" | "environment.update" | "environment.push" | "environment.reveal" | "environment.show" => {
            TargetKind::Environment
        }
        "daemon.restart" | "site_status" | "deploy_log" | "app_log" | "deploy_site" | "rollback_site"
        | "restart_daemon" | "queue_status" | "retry_failed_job" | "site.app_key" | "site.app_key.keep"
        | "ssh_access.grant" | "ssh_access.revoke" | "ssh_key.delete" => TargetKind::Site,
        "token.create" | "token.revoke" => TargetKind::Token,
        "team.invite" | "team.invite.cancel" | "team.join" | "team.leave" | "team.role" | "team.remove" => {
            return Some((TargetKind::User, TargetKey::Unnamed));
        }
        "team.create" => return Some((TargetKind::Team, TargetKey::Unnamed)),
        // The actor is the member. Other members need not read an email address here.
        "two_factor.enable"
        | "two_factor.recovery_codes"
        | "two_factor.disable"
        | "login"
        | "sessions.revoke"
        | "account.rescue"
        | "account.rescue_link" => {
            return Some((TargetKind::User, TargetKey::Unnamed));
        }
        _ if action.starts_with("site.") => TargetKind::Site,
        "server.connect.expire" => return Some((TargetKind::Server, TargetKey::Unnamed)),
        "server.moved" if meta.is_some_and(|m| m.get("server_ids").is_some() || m.get("names").is_some()) => {
            return Some((TargetKind::Server, TargetKey::Unnamed));
        }
        "agent.update" | "agent.configure" => TargetKind::Server,
        _ if action.starts_with("server.") => TargetKind::Server,
        _ if action.starts_with("notification_channel.") => TargetKind::Channel,
        _ if action.starts_with("backup.") || action.starts_with("restore.") => TargetKind::Site,
        _ if action.starts_with("storage.") => TargetKind::Storage,
        _ if action.starts_with("status_page.") => TargetKind::StatusPage,
        _ if action.starts_with("incident.") => TargetKind::Site,
        _ if action.starts_with("github.") => return Some((TargetKind::GitHubApp, TargetKey::Unnamed)),
        _ => return None,
    };

    let key = if kind == TargetKind::Server {
        match entry.server_key() {
            Some(ServerKey::Id(id)) => TargetKey::Id(id),
            Some(ServerKey::PublicId(id)) => TargetKey::PublicId(id),
            Some(ServerKey::Name) => named(),
            None => TargetKey::Unnamed,
        }
    } else {
        named()
    };
    Some((kind, key))
}

/// Whether the entry names a site, or a deployment of one.
pub(crate) fn is_about_a_site(entry: &AuditLog) -> bool {
    matches!(
        target_of(entry),
        Some((TargetKind::Site | TargetKind::Environment | TargetKind::Deployment, _))
    )
}

/// The panel page of a target that exists, as a path. `public_id` is the target's, for the
/// pages that have one in their URL.
fn url_for(kind: TargetKind, public_id: Option<Uuid>) -> laravel::Result<Option<String>> {
    let url = match (kind, public_id) {
        (TargetKind::Deployment, Some(id)) => route!(deployments::show, id)?,
        (TargetKind::Site, Some(id)) => route!(sites::show, id)?,
        (TargetKind::Environment, Some(id)) => route!(sites::show, id, "environment")?,
        (TargetKind::Server, Some(id)) => route!(servers::show, id)?,
        (TargetKind::Token, _) => route!(agents::index)?,
        (TargetKind::Channel, _) => route!(notification_settings::show)?,
        (TargetKind::Storage, _) => route!(storage_connections::index)?,
        (TargetKind::StatusPage, Some(id)) => route!(status_pages::show, id)?,
        (TargetKind::GitHubApp, _) => route!(github_settings::show)?,
        _ => return Ok(None),
    };

    Ok(Some(path_of(&url)))
}

/// `http://panel.test/sites/<id>` as `/sites/<id>`.
fn path_of(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(parsed) => match parsed.query() {
            Some(query) => format!("{}?{query}", parsed.path()),
            None => parsed.path().to_owned(),
        },
        Err(_) => url.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ActorType;
    use laravel::time::{Dates, ToSpan};
    use serde_json::json;

    #[test]
    fn replacing_recovery_codes_names_the_change_and_only_the_person() {
        let entry = AuditLog {
            id: 1,
            team_id: 1,
            actor_type: ActorType::User,
            actor_name: "Alex".into(),
            action: "two_factor.recovery_codes".into(),
            target: String::new(),
            result: "succeeded".into(),
            meta: None,
            created_at: Timestamp::UNIX_EPOCH,
            updated_at: Timestamp::UNIX_EPOCH,
            team: Default::default(),
            __connection: Default::default(),
        };
        assert_eq!(super::super::describe(&entry, false), "replaced their recovery codes.");
        assert!(matches!(
            target_of(&entry),
            Some((TargetKind::User, TargetKey::Unnamed))
        ));
    }

    #[test]
    fn a_server_entry_follows_its_id_even_when_the_name_now_belongs_to_another() {
        let first = laravel::str::uuid7();
        let mut records = Records::default();
        let replacement = laravel::str::uuid7();
        let at = Timestamp::UNIX_EPOCH.plus(1.second());
        records.servers.add(1, "renamed".into(), first, Timestamp::UNIX_EPOCH);
        records.servers.add(2, "web".into(), replacement, at);

        let link = |action: &str, meta: Value| {
            let entry = AuditLog {
                id: 1,
                team_id: 1,
                actor_type: ActorType::Sokmo,
                actor_name: "Sokmo".into(),
                action: action.into(),
                target: "web".into(),
                result: "succeeded".into(),
                meta: Some(meta),
                created_at: Timestamp::UNIX_EPOCH,
                updated_at: Timestamp::UNIX_EPOCH,
                team: Default::default(),
                __connection: Default::default(),
            };
            let (kind, key) = target_of(&entry)?;
            records.find(kind, &key).flatten()
        };

        assert_eq!(link("server.provision", json!({"server_id": 1})), Some(first));
        assert_eq!(link("server.address", json!({"server": first})), Some(first));
        assert_eq!(link("agent.update", json!({"server_id": 1})), Some(first));
        assert_eq!(link("server.provision", json!({"server_id": 3})), None);
        assert_eq!(link("server.address", json!({"server": "bad id"})), None);
        assert_eq!(link("server.risk_accept", json!({"server_id": first})), Some(first));
        assert_eq!(link("server.moved", json!({"server_ids": [1, 2]})), None);
        // A name alone cannot link an entry from before the replacement existed.
        assert_eq!(link("server.provision", json!({})), None);
        assert_eq!(
            records.servers.find(&TargetKey::Name("web".into(), at)),
            Some(replacement)
        );
    }
}
