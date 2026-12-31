use super::droplets::{self, Reporter};
use super::found_programs::{self, FoundProgram};
use super::sokmo_before::OldAgent;
use super::{server_addresses, server_names, server_pairs};
use crate::config::sokmo::Sokmo;
use crate::models::{
    AccessToken, ActorType, AuditLog, ClaimedKey, ConnectToken, Droplet, DropletState, POSTGRES_DEFAULT, Project,
    Provider, Server, ServerPair, ServerRole, ServerStatus, SshKey, Team, TeamRole, User, WebServer, parse_public_key,
};
use crate::notifications::is_public_ip;
use crate::services::public_http::is_own_public;
use crate::services::remote::Remote;
use crate::services::{commands, health_report, ssh_keys};
use laravel::db::exists;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::stream::TryStreamExt;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sokmo_engine::RunnerError;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

#[derive(Serialize)]
pub struct Command {
    pub id: Uuid,
    #[serde(skip)]
    pub url: String,
    pub command: String,
    pub wget_command: String,
    pub expires_at: Timestamp,
}

pub fn origin() -> laravel::Result<String> {
    validated_origin(&laravel::config().app.url)
}

/// Why this panel can't connect a server yet: servers call it back, and only over HTTPS.
#[derive(Serialize)]
pub struct MissingAddress {
    pub current: String,
    /// The settings file, on the machine that runs the panel.
    pub file: &'static str,
    pub local: bool,
    /// The panel runs from the Docker image, so the address is a setting of its container.
    pub docker: bool,
}

pub fn missing_address() -> Option<MissingAddress> {
    let app = &laravel::config().app;
    let local = !app.env.is_production();
    origin().is_err().then(|| MissingAddress {
        current: app.url.clone(),
        // Where `ops/install.sh` puts it.
        file: if local {
            ".env"
        } else {
            "/home/sokmo-panel/panel/shared/.env"
        },
        local,
        docker: laravel::config().section::<Sokmo>().docker,
    })
}

pub(crate) fn validated_origin(raw: &str) -> laravel::Result<String> {
    let url = url::Url::parse(raw)
        .ok()
        .filter(|u| {
            u.scheme() == "https"
                && u.host().is_some()
                && u.path() == "/"
                && u.username().is_empty()
                && u.password().is_none()
                && u.query().is_none()
                && u.fragment().is_none()
        })
        .ok_or_else(|| laravel::Error::msg("Set APP_URL to the panel’s HTTPS origin."))?;
    let origin = url.origin().ascii_serialization();
    if !origin
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b":/.-".contains(&b))
    {
        return Err(laravel::Error::msg("Use an HTTPS panel domain."));
    }
    Ok(origin)
}

pub async fn draft(
    user: &User,
    name: Option<&str>,
    postgres_version: Option<i16>,
    provider: Option<Provider>,
    role: ServerRole,
    web_server: WebServer,
    project_id: Option<Uuid>,
) -> laravel::Result<Command> {
    laravel::db::transaction(async |_| {
        lock_user(user).await?;
        let project = Project::resolve(user.current_team_id, project_id).await?;
        // The form again for the same server. Another name or role is another server, and both commands work.
        let same = Server::query().filter(Server::project_id.eq(project.id) & Server::role.eq(role));
        let mut drafts = ConnectToken::unused_drafts();
        if let Some(name) = name {
            let named = same.clone().filter(Server::name.eq(name)).select_column(Server::id);
            drafts = drafts.filter(ConnectToken::use_hostname.eq(true) | ConnectToken::server_id.is_in(named));
        }
        if let Some(candidate) = drafts
            .filter(ConnectToken::team_id.eq(user.current_team_id) & ConnectToken::user_id.eq(user.id))
            .filter(ConnectToken::server_id.is_in(same.select_column(Server::id)))
            // Those have a command of their own, which must go on working.
            .filter(!exists(ServerPair::query().filter(
                ServerPair::app_server_id.eq(ConnectToken::server_id)
                    | ServerPair::database_server_id.eq(ConnectToken::server_id),
            )))
            .order_by(ConnectToken::id.desc())
            .first()
            .await?
            && let Some((mut server, token)) = lock_draft(&candidate).await?
            && server.project_id == project.id
        {
            let use_hostname = token.use_hostname && name.is_none();
            let detect_provider = token.detect_provider && provider.is_none();
            token.delete().await?;
            let name = name.unwrap_or(&server.name).to_owned();
            server.set_provider(provider).await?;
            update!(server {
                name,
                role,
                web_server: web_server.on(role),
                postgres_version: postgres_version.unwrap_or(server.postgres_version),
            })
            .await?;
            return issue(user, &server, use_hostname, detect_provider).await;
        }

        let postgres_version = postgres_version.unwrap_or(POSTGRES_DEFAULT);
        let mut server = new_draft(
            user,
            &project,
            name.unwrap_or("new-server"),
            role,
            web_server,
            postgres_version,
        )
        .await?;
        if let Some(provider) = &provider {
            update!(server { provider }).await?;
        }
        issue(user, &server, name.is_none(), provider.is_none()).await
    })
    .await
}

/// A server that nobody knows an address of yet.
pub(super) async fn new_draft(
    user: &User,
    project: &Project,
    name: &str,
    role: ServerRole,
    web_server: WebServer,
    postgres_version: i16,
) -> laravel::Result<Server> {
    let keys = ssh_keys::generate("sokmo@bootstrap")?;
    create!(Server {
        team_id: user.current_team_id,
        project_id: project.id,
        role,
        web_server: web_server.on(role),
        name,
        provider: Provider::default(),
        ip_address: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        postgres_version,
        ssh_private_key: keys.private_key,
        ssh_public_key: keys.public_key,
    })
    .await
}

// Serialize drafts and key claims across servers. Always lock the user before the server.
pub(crate) async fn lock_user(user: &User) -> laravel::Result<()> {
    User::query()
        .filter(User::id.eq(user.id))
        .lock_for_update()
        .value(User::id)
        .await?
        .or_abort(404)?;
    Ok(())
}

// Reports, renewals and manual edits take this same server lock. Recheck the token and
// related rows after acquiring it, in case something changed while we waited.
async fn lock_draft(candidate: &ConnectToken) -> laravel::Result<Option<(Server, ConnectToken)>> {
    let Some(server) = Server::query()
        .filter(Server::id.eq(candidate.server_id))
        .lock_for_update()
        .first()
        .await?
    else {
        return Ok(None);
    };
    let token = ConnectToken::unused_drafts()
        .filter(ConnectToken::id.eq(candidate.id) & ConnectToken::server_id.eq(server.id))
        .filter(ConnectToken::team_id.eq(candidate.team_id) & ConnectToken::user_id.eq(candidate.user_id))
        .first()
        .await?;
    Ok(token.map(|token| (server, token)))
}

pub async fn expire_drafts() -> laravel::Result<()> {
    let cutoff = laravel::now().minus(24.hours()).timestamp();
    let mut candidates = ConnectToken::unused_drafts()
        .filter(ConnectToken::expires_at.lt(cutoff))
        .lazy_by_id(100);
    while let Some(candidate) = candidates.try_next().await? {
        laravel::db::transaction(async |_| {
            let Some((server, token)) = lock_draft(&candidate).await? else {
                return Ok(());
            };
            if token.expires_at >= cutoff || partner_is_there(&server).await? {
                return Ok(());
            }
            create!(AuditLog {
                team_id: server.team_id,
                actor_type: ActorType::Sokmo,
                actor_name: "Sokmo",
                action: "server.connect.expire",
                target: &server.name,
                result: "succeeded",
                meta: Some(json!({"server": server.public_id})),
            })
            .await?;
            server.delete().await?;
            Ok(())
        })
        .await?;
    }
    Ok(())
}

/// Whether it is half of a pair whose other server answered already. That one still waits for it.
async fn partner_is_there(server: &Server) -> laravel::Result<bool> {
    let Some(pair) = ServerPair::of(server.id).await? else {
        return Ok(false);
    };
    let partner = pair.partner_of(server.id);
    Ok(!ConnectToken::unused_drafts()
        .filter(ConnectToken::server_id.eq(partner))
        .exists()
        .await?)
}

pub async fn renew(user: &User, server: &Server) -> laravel::Result<Command> {
    laravel::db::transaction(async |_| {
        lock_user(user).await?;
        let current = Server::query()
            .filter(Server::id.eq(server.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        let token = ConnectToken::for_server(current.id).await?.or_abort(404)?;
        if let Some(droplet) = Droplet::for_server(current.id).await?
            && droplet.state != DropletState::Active
        {
            return Err(laravel::abort(409));
        }
        if current.known_status() != ServerStatus::Waiting
            || token.team_id != user.current_team_id
            || current.team_id != token.team_id
        {
            return Err(laravel::abort(404));
        }
        let use_hostname = token.use_hostname;
        let detect_provider = token.detect_provider;
        token.delete().await?;
        issue(user, &current, use_hostname, detect_provider).await
    })
    .await
}

pub(crate) async fn issue(
    user: &User,
    server: &Server,
    use_hostname: bool,
    detect_provider: bool,
) -> laravel::Result<Command> {
    let panel = origin()?;
    let secret = laravel::str::random(48);
    let expires_at = laravel::now().plus(1.hours()).timestamp();
    let token = create!(ConnectToken {
        server_id: server.id,
        team_id: server.team_id,
        user_id: user.id,
        token_hash: AccessToken::hash(&secret),
        expires_at,
        use_hostname,
        detect_provider,
    })
    .await?;
    AuditLog::user(
        user,
        "server.connect.create",
        &server.name,
        "succeeded",
        Some(serde_json::json!({"server":server.public_id})),
    )
    .await?;
    let url = format!("{panel}/connect/{secret}");
    Ok(Command {
        id: server.public_id,
        command: format!("curl -fsSL {url} | sudo bash"),
        wget_command: format!("wget -qO- {url} | sudo bash"),
        url,
        expires_at: token.expires_at,
    })
}

pub async fn owner_keys(server: &Server) -> laravel::Result<Vec<String>> {
    let owners: Vec<_> = Team::find_or_fail(server.team_id)
        .await?
        .users()
        .joined()
        .get()
        .await?
        .into_iter()
        .filter(|m| m.join.role == TeamRole::Owner)
        .map(|m| m.model.id)
        .collect();
    let mut keys = SshKey::query()
        .filter(SshKey::user_id.is_in(owners.clone()))
        .pluck(SshKey::fingerprint)
        .await?;
    let claims = server.claimed_root_keys.iter();
    let theirs = claims.filter(|claim| owners.contains(&claim.user_id));
    keys.extend(theirs.map(|claim| claim.fingerprint.clone()));
    let panel = server.ssh_public_key.as_deref().and_then(ssh_keys::fingerprint);
    keys.retain(|key| panel.as_ref().is_some_and(|own| key != own));
    Ok(keys)
}

/// How an owner gets in once SSH passwords are off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WayIn {
    None,
    /// A key is on root, which shows only its public half. Nobody signed in with it lately.
    Untried,
    Proven,
}

pub(crate) async fn way_in(server: &Server, token: Option<&ConnectToken>) -> laravel::Result<WayIn> {
    let mut keys = owner_keys(server).await?;
    keys.retain(|key| server.has_root_key(token, key));
    Ok(if keys.is_empty() {
        WayIn::None
    } else if keys.iter().any(|key| token.is_some_and(|token| token.signed_in(key))) || made_here(server).await? {
        WayIn::Proven
    } else {
        WayIn::Untried
    })
}

/// Sokmo made this droplet a moment ago and gave it the keys. Nobody has signed in yet.
pub(crate) async fn made_here(server: &Server) -> laravel::Result<bool> {
    Droplet::query().filter(Droplet::server_id.eq(server.id)).exists().await
}

/// Whether the setup of a connected server waits only for an owner to sign in once.
pub(crate) async fn waits_for_sign_in(server: &Server, token: Option<&ConnectToken>) -> laravel::Result<bool> {
    Ok(server.known_status() == ServerStatus::Waiting
        && server.provision_step < 4
        && !server.console_access
        && !server.adding_root_key()
        && !server.needs_an_answer()
        && !server.ip_address.is_unspecified()
        && server.host_key.is_some()
        && token.is_some_and(ConnectToken::passed)
        && way_in(server, token).await? == WayIn::Untried)
}

/// Whether the setup may turn off SSH passwords without another question.
pub(crate) async fn access_proven(server: &Server, token: Option<&ConnectToken>) -> laravel::Result<bool> {
    Ok(server.known_status() == ServerStatus::Waiting
        && server.provision_step < 4
        && !server.console_access
        && way_in(server, token).await? == WayIn::Proven)
}

/// Asks the server whether an owner signed in with a key that is on root. If so, the setup starts.
pub async fn look_for_sign_in(user: &User, server: &Server, remote: &dyn Remote) -> laravel::Result<()> {
    let token = ConnectToken::for_server(server.id).await?;
    if !waits_for_sign_in(server, token.as_ref()).await? {
        return Ok(());
    }
    // It may be out of reach for a moment. The page asks again.
    let Ok(connection) = remote.connect(server).await else {
        return Ok(());
    };
    let Ok(seen) = commands::require(&connection, &commands::signed_in_keys()).await else {
        return Ok(());
    };
    laravel::db::transaction(async |_| {
        let current = Server::query().lock_for_update().find_or_fail(server.id).await?;
        let token = ConnectToken::for_server(current.id).await?;
        let same = current.host_key == server.host_key
            && (current.ip_address, current.ssh_port) == (server.ip_address, server.ssh_port);
        let mut keys = owner_keys(&current).await?;
        keys.retain(|key| current.has_root_key(token.as_ref(), key) && seen.lines.contains(key));
        let (Some(key), true) = (keys.first(), same && waits_for_sign_in(&current, token.as_ref()).await?) else {
            return Ok(());
        };
        // The setup can come back with a question, and its answer needs this again.
        if let Some(mut token) = token {
            token.note_sign_in(key).await?;
        }
        start_after_command(user, current).await
    })
    .await
}

async fn start_after_command(user: &User, server: Server) -> laravel::Result<()> {
    let meta = json!({ "console_access": false });
    AuditLog::on_server(user, &server, "server.provision", "queued", Some(meta)).await?;
    start(server, false).await
}

pub async fn start(mut server: Server, console_access: bool) -> laravel::Result<()> {
    server.ensure_known()?;
    // The last gate: whoever starts it, nothing is changed under a program that runs there.
    if server.needs_an_answer() {
        return Err(laravel::abort(409));
    }
    update!(server {
        status: ServerStatus::Provisioning,
        provision_started_at: laravel::now(),
        maintenance_id: laravel::str::uuid(),
        maintenance_claimed: false,
        provision_error: None::<String>,
        console_access
    })
    .await?;
    crate::jobs::ProvisionServer::new(server).dispatch().await?;
    Ok(())
}

/// How long the panel tries to sign in at an address while an owner waits for the page.
const LOOK_FOR: Duration = Duration::from_secs(20);

const PUBLIC_IP: &str = "Public IP";

/// Checks that the panel does itself.
const TWICE: &str = "Not in Sokmo yet";
const IN_THE_WAY: &str = "Room for Sokmo";
const NOT_LOOKED: &str = "Programs on this server";

/// Whether the package source has the agent that the chosen web server needs. Asked only for one
/// that the first agents do not know.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AgentOffer {
    Ok,
    TooOld,
    Unreachable,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Report {
    hostname: String,
    #[serde(default, deserialize_with = "reported_provider")]
    provider: Provider,
    ipv4: Option<Ipv4Addr>,
    private_ipv4: Option<Ipv4Addr>,
    ipv6: Option<Ipv6Addr>,
    /// Every address that the server found on itself.
    #[serde(default)]
    addresses: Vec<IpAddr>,
    /// The panel writes it, never the server: the public address that the command called from, when the server has
    /// none of its own.
    #[serde(default)]
    seen: Option<IpAddr>,
    ports: Vec<u16>,
    host_key: String,
    root_keys: Vec<String>,
    #[serde(default, deserialize_with = "public_key_lines")]
    root_public_keys: Vec<String>,
    /// The keys that signed in lately. A script from before Sokmo asked leaves it out.
    #[serde(default)]
    signed_in_keys: Vec<String>,
    ram_mb: u32,
    cpus: u32,
    disk_mb: u64,
    free_mb: u64,
    ubuntu: bool,
    #[serde(default)]
    os_name: String,
    x86_64: bool,
    systemd: bool,
    container: bool,
    panel: bool,
    mirrors: bool,
    #[serde(default)]
    failed_mirrors: Vec<String>,
    #[serde(default)]
    agent: Option<AgentOffer>,
    root_login: bool,
    installed: bool,
    /// Left out by a script from before Sokmo looked for them. That says nothing, so nothing changes.
    #[serde(default)]
    programs: Option<Vec<FoundProgram>>,
    /// False when the server could not say what runs there, which is not the same as nothing.
    #[serde(default = "yes")]
    looked: bool,
    /// The key of an earlier Sokmo is on it.
    #[serde(default)]
    before: Option<OldAgent>,
    /// The first of two reports: it asks whether the key may be added.
    #[serde(default)]
    asks: bool,
}

fn yes() -> bool {
    true
}

fn public_key_lines<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    Ok(value
        .as_array()
        .into_iter()
        .flatten()
        .take(20)
        .filter_map(Value::as_str)
        .filter(|line| line.len() <= 4096 && !line.contains('\n'))
        .map(str::to_owned)
        .collect())
}

#[derive(Serialize)]
pub(crate) struct ReportedRootKey {
    #[serde(skip)]
    pub line: String,
    pub fingerprint: String,
    pub kind: &'static str,
    pub comment: String,
}

impl ReportedRootKey {
    pub fn name(&self, server: &Server) -> String {
        if self.comment.is_empty() {
            format!("Key on {}", server.name)
        } else {
            self.comment.clone()
        }
    }

    fn parse(line: &str) -> Option<Self> {
        let (algorithm, rest) = line.trim_start_matches([' ', '\t']).split_once([' ', '\t'])?;
        let kind = match algorithm {
            "ssh-ed25519" => "ED25519",
            "ssh-rsa" => "RSA",
            "ecdsa-sha2-nistp256" | "ecdsa-sha2-nistp384" | "ecdsa-sha2-nistp521" => "ECDSA",
            _ => return None,
        };
        let rest = rest.trim_start_matches([' ', '\t']);
        let (blob, comment) = rest.split_once([' ', '\t']).unwrap_or((rest, ""));
        let parsed = parse_public_key(&format!("{algorithm} {blob}")).ok()?;
        // Settings keeps only simple comments on the key line. Keep readable names separately.
        let comment: String = comment
            .chars()
            .filter(|c| {
                !c.is_control()
                    && !matches!(c, '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
            })
            .skip_while(|c| c.is_whitespace())
            .take(100)
            .collect();
        let comment = comment.trim_end().to_owned();
        let mut line = parsed.line;
        if !comment.is_empty() {
            line.push(' ');
            line.push_str(&comment);
        }
        Some(Self {
            line,
            fingerprint: parsed.fingerprint,
            kind,
            comment,
        })
    }
}

pub(crate) fn claimable_keys(server: &Server, token: &ConnectToken) -> Vec<ReportedRootKey> {
    let Some(report) = &token.report else { return vec![] };
    if token.server_id != server.id
        || token.team_id != server.team_id
        || token.confirmation().is_some()
        || !report["failures"].as_array().is_some_and(Vec::is_empty)
    {
        return vec![];
    }
    let Ok(facts) = serde_json::from_value::<Report>(report["facts"].clone()) else {
        return vec![];
    };
    facts.plain_keys(server.ssh_public_key.as_deref())
}

fn reported_provider<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Provider, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::String(name) => Provider::named(name).unwrap_or_default(),
        _ => Provider::Custom,
    })
}

impl Report {
    fn plain_keys(&self, panel_key: Option<&str>) -> Vec<ReportedRootKey> {
        let Some(panel) = panel_key.and_then(ssh_keys::fingerprint) else {
            return vec![];
        };
        let mut seen = std::collections::HashSet::new();
        self.root_public_keys
            .iter()
            .filter_map(|line| ReportedRootKey::parse(line))
            .filter(|key| key.fingerprint != panel && self.root_keys.contains(&key.fingerprint))
            .filter(|key| seen.insert(key.fingerprint.clone()))
            .collect()
    }

    fn provider_for(&self, current: Provider, detect: bool) -> Provider {
        if detect && current == Provider::Custom {
            self.provider.clone()
        } else {
            current
        }
    }

    fn requirements(&self) -> [(&'static str, bool, &'static str); 9] {
        [
            ("x86-64 processor", self.x86_64, "Use an x86-64 server."),
            (
                "systemd",
                self.systemd,
                "Sokmo needs systemd. Use a server that starts Ubuntu with it.",
            ),
            (
                "Virtual or physical server",
                !self.container,
                "Use a virtual machine instead of a container.",
            ),
            (
                "Disk space",
                self.free_mb >= 2048,
                "Free up at least 2 GB of disk space.",
            ),
            ("Panel reachable", self.panel, "Allow outbound HTTPS to the panel."),
            (
                PUBLIC_IP,
                self.ipv4.is_some() || self.ipv6.is_some() || self.seen.is_some(),
                "Give it one, or enter its details by hand.",
            ),
            (
                "OpenSSH port",
                !self.ports.is_empty(),
                "Start OpenSSH and check the SSH port.",
            ),
            (
                "SSH host key",
                !self.host_key.is_empty(),
                "Generate an Ed25519 host key with ssh-keygen -A.",
            ),
            (
                "Root key login",
                self.root_login,
                "Allow root key login during setup. Set PermitRootLogin prohibit-password and reload SSH.",
            ),
        ]
    }

    /// Where Sokmo signs in.
    pub(crate) fn port(&self) -> u16 {
        self.ports.first().copied().unwrap_or(22)
    }

    pub(crate) fn checks(&self, state: &Value) -> Vec<(&'static str, crate::models::StepStatus)> {
        use crate::models::StepStatus::{Failed, Ok, Skipped};
        let found = |key: &str| state[key] == true;
        let state = |passed| if passed { Ok } else { Failed };
        let mut checks = vec![("Ubuntu 24.04 or 26.04", state(self.ubuntu))];
        checks.extend(
            self.requirements()
                .into_iter()
                .map(|(label, passed, _)| (label, state(passed))),
        );
        checks.push(("Memory", state(self.ram_mb >= 900 && !found("small"))));
        checks.push(("Ubuntu mirrors", state(self.mirrors && self.failed_mirrors.is_empty())));
        if let Some(offer) = self.agent {
            checks.push(("Sokmo agent for this web server", state(offer == AgentOffer::Ok)));
        }
        if !self.looked {
            checks.push((NOT_LOOKED, Failed));
        }
        for (key, label) in [("twice", TWICE), ("in_the_way", IN_THE_WAY)] {
            if found(key) {
                checks.push((label, Failed));
            }
        }
        let installed = if !self.installed && (self.asks || checks.iter().any(|(_, status)| *status == Failed)) {
            Skipped
        } else {
            state(self.installed)
        };
        checks.push(("Panel SSH key", installed));
        if found("host_changed") {
            checks.push(("Host key matches", Failed));
        }
        checks
    }

    pub(crate) fn failures(&self) -> Vec<String> {
        let mut failures = Vec::new();
        if !self.ubuntu {
            let found = if self.os_name.is_empty() {
                String::new()
            } else {
                format!(", and this server runs {}", self.os_name)
            };
            failures.push(format!(
                "Sokmo supports Ubuntu 24.04 and 26.04 LTS{found}. Use a server with one of these versions."
            ));
        }
        failures.extend(
            self.requirements()
                .into_iter()
                .filter(|(_, ok, _)| !ok)
                .map(|(label, _, hint)| match (label, self.addresses.as_slice()) {
                    (PUBLIC_IP, []) => format!("Sokmo found no public address on this server. {hint}"),
                    (PUBLIC_IP, own) => {
                        let own = own.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
                        format!("Sokmo found only {own} on this server, and no public address. {hint}")
                    }
                    _ => hint.to_owned(),
                }),
        );
        if self.ram_mb < 900 {
            failures.push(format!("Needs at least 1 GB of RAM (found {} MiB)", self.ram_mb));
        }
        if !self.mirrors && self.failed_mirrors.is_empty() {
            failures.push("Check the Ubuntu mirrors configured for apt.".to_owned());
        }
        for uri in &self.failed_mirrors {
            failures.push(format!("Cannot reach apt mirror {uri}."));
        }
        match self.agent {
            None | Some(AgentOffer::Ok) => {}
            Some(AgentOffer::TooOld) => {
                let (major, minor, patch) = sokmo_engine::agent::WEB_SERVER_AGENT;
                failures.push(format!(
                    "The web server you picked needs Sokmo agent {major}.{minor}.{patch}, which is not released yet. Pick Caddy under Server options, or run the command again later."
                ));
            }
            Some(AgentOffer::Unreachable) => {
                failures.push(
                    "Cannot read apt.sokmo.io, where the Sokmo agent comes from. Check the network and DNS.".to_owned(),
                );
            }
        }
        if !self.looked {
            failures.push(
                "Sokmo could not see which programs run on this server. The command says how to find out why."
                    .to_owned(),
            );
        }
        if failures.is_empty() && !self.installed && !self.asks {
            failures.push("Check permissions on /root/.ssh.".to_owned());
        }
        failures
    }
    pub(crate) fn validate(&self) -> laravel::Result<()> {
        for uri in &self.failed_mirrors {
            let url = url::Url::parse(uri).map_err(|_| laravel::abort(422))?;
            if !matches!(url.scheme(), "http" | "https")
                || !url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some()
            {
                return Err(laravel::abort(422));
            }
        }
        if self.os_name.len() > 128
            || self.os_name.chars().any(char::is_control)
            || self.hostname.is_empty()
            || self.hostname.len() > 253
            || !self
                .hostname
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            || self.cpus == 0
            || self.free_mb > self.disk_mb
            || self.ports.len() > 64
            || self.ports.contains(&0)
            || self
                .programs
                .as_ref()
                .is_some_and(|programs| programs.len() > 20 || !programs.iter().all(FoundProgram::is_valid))
            || self.before.as_ref().is_some_and(|before| !before.is_valid())
            || self.private_ipv4.is_some_and(|ip| !ip.is_private())
            || self.ipv4.is_some_and(|ip| !is_public_ip(ip.into()))
            || self.ipv6.is_some_and(|ip| !is_public_ip(ip.into()))
            || self.addresses.len() > 8
            || self.root_keys.len() > 256
            || self.signed_in_keys.len() > 50
            || self.root_keys.iter().chain(&self.signed_in_keys).any(|k| {
                k.len() != 50
                    || !k.starts_with("SHA256:")
                    || !k[7..].bytes().all(|b| b.is_ascii_alphanumeric() || b"+/".contains(&b))
            })
        {
            return Err(laravel::abort(422));
        }
        if !self.host_key.is_empty() {
            let key = ssh_key::PublicKey::from_openssh(&self.host_key).map_err(|_| laravel::abort(422))?;
            if key.algorithm() != ssh_key::Algorithm::Ed25519
                || !key.comment().is_empty()
                || key.to_openssh().ok().as_ref() != Some(&self.host_key)
            {
                return Err(laravel::abort(422));
            }
        }
        Ok(())
    }
}

/// The address that the panel uses from now on for a server that called from `source`. A server prefers
/// IPv6, and behind a proxy it can call a panel that has no IPv6 itself. Not called in a transaction.
pub(crate) async fn main_address(report: &Report, source: IpAddr, remote: &dyn Remote) -> IpAddr {
    let Some(v4) = report
        .ipv4
        .filter(|_| report.ipv6.map(IpAddr::V6) == Some(source) && report.validate().is_ok())
    else {
        return source;
    };
    let port = report.port();
    if remote.reaches(SocketAddr::new(source, port)).await {
        source
    } else {
        v4.into()
    }
}

/// Why the address that an owner confirms is not the one of this server. Only for an address that the server did not
/// name itself: the way out of its network can be another machine. Signs in there, with the host key of the report.
pub(crate) async fn wrong_address(
    server: &Server,
    token: &ConnectToken,
    remote: &dyn Remote,
) -> laravel::Result<Option<String>> {
    let report = token.report.as_ref().or_abort(409)?;
    let facts: Report = serde_json::from_value(report["facts"].clone())?;
    let Some(address) = facts.seen else { return Ok(None) };
    let port = facts.port();
    let mut there = server.clone();
    there.ip_address = address;
    there.ssh_port = i32::from(port);
    there.host_key = Some(facts.host_key);
    let look = async {
        let connection = remote.connect(&there).await?;
        commands::require(&connection, &commands::sign_in()).await
    };
    let error = match tokio::time::timeout(LOOK_FOR, look).await {
        Ok(Ok(_)) => return Ok(None),
        Ok(Err(error)) => Some(error),
        Err(_) => None,
    };
    let other = error
        .as_ref()
        .and_then(|error| error.downcast_ref())
        .is_some_and(|error| matches!(error, RunnerError::HostKeyMismatch { .. }));
    Ok(Some(if other {
        format!(
            "Another machine answers at {address}, port {port}: it has another SSH host key than your server. Enter the \
             address and the port that lead to your server."
        )
    } else {
        format!(
            "Sokmo can’t sign in at {address}, port {port}. Let Sokmo reach this port in the firewall of your provider and \
             try again, or enter another address."
        )
    }))
}

/// Called with the draft locked so only one successful report can consume its token.
pub(crate) async fn record(
    mut report: Report,
    mut token: ConnectToken,
    mut server: Server,
    user: &User,
    source: IpAddr,
    main: IpAddr,
    confirmed: bool,
) -> laravel::Result<Value> {
    if server.adding_root_key() {
        return Err(laravel::abort(423));
    }
    report.validate()?;
    // Neither uses up the command. The droplet's own script tries again after a while.
    match droplets::reporter(&server, report.ipv4).await? {
        Reporter::Expected => {}
        Reporter::TooEarly => return Ok(json!({"proceed":false,"connected":false,"retryable":true})),
        Reporter::Stranger => return Ok(json!({"proceed":false,"connected":false,"retryable":false})),
    }
    report.root_public_keys = report
        .plain_keys(server.ssh_public_key.as_deref())
        .into_iter()
        .map(|key| key.line)
        .collect();
    report.seen = Some(source).filter(|ip| report.ipv4.is_none() && report.ipv6.is_none() && is_own_public(*ip));
    let mut failures = report.failures();
    let host_changed =
        !report.host_key.is_empty() && server.host_key.as_ref().is_some_and(|old| old != &report.host_key);
    if host_changed {
        failures.push("The SSH host key changed. Verify the server before getting a new command.".to_owned());
    }
    let twice = the_same_machine(&report, &server).await?;
    let mut in_the_way = found_programs::in_the_way(
        report.programs.as_deref().unwrap_or_default(),
        server.role,
        server.web_server,
    );
    if let Some(old) = report.before.as_ref().filter(|_| twice.is_none()) {
        in_the_way.extend(old.refusal(&server).await?);
    }
    let small = server_pairs::too_small_for(&server, report.ram_mb).await?;
    let mut state = json!({"host_changed":host_changed,"twice":twice.is_some(),"in_the_way":!in_the_way.is_empty(),
        "small":small.is_some()});
    // The command prints it, so it is one line without quotes.
    let message = twice
        .iter()
        .chain(&in_the_way)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" ");
    failures.extend(twice.iter().cloned().chain(in_the_way).chain(small));
    if report.asks && failures.is_empty() {
        return Ok(json!({"add_key":true,"proceed":false,"connected":false,"retryable":true}));
    }
    if twice.is_some() {
        // It says nothing about the server that the command is for, so that one stays as it was.
        state["facts"] = json!(report);
        state["failures"] = json!(failures);
        update!(token { report: Some(state) }).await?;
        let meta = json!({"server":server.public_id,"source":source,"queued":false});
        AuditLog::for_team(
            user,
            server.team_id,
            "server.connect.use",
            &server.name,
            "failed",
            Some(meta),
        )
        .await?;
        return Ok(json!({"proceed":false,"connected":false,"retryable":true,"message":message}));
    }
    let v4 = report.ipv4.map(IpAddr::V4);
    let v6 = report.ipv6.map(IpAddr::V6);
    // DigitalOcean told Sokmo the IPv4 address of a droplet, and nothing about another one.
    let matched = v4 == Some(source) || (v6 == Some(source) && !made_here(&server).await?);
    let ip = if matched {
        main
    } else {
        // One that was only seen is not the server's until an owner says so, also beside a check that failed.
        let seen = report.seen.filter(|_| confirmed || failures.is_empty());
        v4.or(v6).or(seen).unwrap_or(server.ip_address)
    };
    let second = server_addresses::beside(ip, v4, v6);
    let tried = second.is_some() && second == server.second_ip_address;
    let port = i32::from(report.port());
    let name = if token.use_hostname {
        server_names::from_host(&report.hostname)
    } else {
        server.name.clone()
    };
    if name.is_empty() {
        return Err(laravel::abort(422));
    }
    let mismatch = !confirmed && !matched;
    if mismatch && failures.is_empty() {
        let mut confirmation = json!({"source":source, "address":ip, "nonce":laravel::str::random(32)});
        if report.seen.is_some() {
            confirmation["own"] = json!(report.addresses);
        }
        update!(token {
            report: Some(json!({"facts":report, "failures":failures, "confirmation":confirmation})),
            used_at: Some(laravel::now().timestamp())
        })
        .await?;
        AuditLog::for_team(
            user,
            server.team_id,
            "server.connect.use",
            &name,
            "pending",
            Some(json!({"server":server.public_id, "source":source, "address":ip, "queued":false})),
        )
        .await?;
        return Ok(json!({"proceed":false,"connected":true,"answer":true,"retryable":false}));
    }
    if !mismatch && !report.host_key.is_empty() && server.host_key.is_none() {
        update!(server {
            host_key: Some(report.host_key.as_str()),
            host_key_fingerprint: ssh_keys::fingerprint(&report.host_key),
            host_key_trusted_at: Some(laravel::now().timestamp())
        })
        .await?;
    }
    let provider = report.provider_for(server.provider.clone(), token.detect_provider);
    server.set_provider(Some(provider)).await?;
    update!(server {
        name: &name,
        ip_address: ip,
        second_ip_address: second,
        second_ip_answers: server.second_ip_answers.filter(|_| tried),
        second_ip_checked_at: server.second_ip_checked_at.filter(|_| tried),
        private_ip_address: report.private_ipv4.map(IpAddr::V4),
        ssh_port: port,
        verified_root_keys: Vec::<String>::new(),
        claimed_root_keys: Vec::<ClaimedKey>::new(),
        size_label: format!(
            "{} MB · {} vCPU · {} GB",
            report.ram_mb,
            report.cpus,
            report.disk_mb / 1024
        ),
        os_version: health_report::ubuntu_release(&report.os_name),
    })
    .await?;
    if let Some(programs) = report.programs.clone() {
        found_programs::remember(&mut server, programs, report.before.clone()).await?;
    }
    let answer = failures.is_empty() && server.needs_an_answer();
    let retryable = !failures.is_empty() && !host_changed;
    state["facts"] = json!(report);
    state["failures"] = json!(failures);
    update!(token {
        report: Some(state),
        used_at: (!retryable).then(|| laravel::now().timestamp())
    })
    .await?;
    let proceed = failures.is_empty() && !answer && way_in(&server, Some(&token)).await? == WayIn::Proven;
    let action = if confirmed {
        "server.connect.confirm"
    } else {
        "server.connect.use"
    };
    let result = if failures.is_empty() { "succeeded" } else { "failed" };
    let meta = json!({"server":server.public_id,"source":source,"queued":proceed});
    AuditLog::user(user, action, &name, result, Some(meta)).await?;
    if proceed {
        start_after_command(user, server).await?;
    }
    let mut reply = json!({"proceed":proceed,"connected":failures.is_empty(),"retryable":retryable});
    if answer {
        reply["answer"] = json!(true);
    }
    if !message.is_empty() {
        reply["message"] = json!(message);
    }
    Ok(reply)
}

/// Why this machine cannot be another server of the team: it is one already. Another team is not looked at,
/// because anybody can read the host key of a server and report it.
async fn the_same_machine(report: &Report, server: &Server) -> laravel::Result<Option<String>> {
    let Some(fingerprint) = ssh_keys::fingerprint(&report.host_key) else {
        return Ok(None);
    };
    let name = known_as(server, &fingerprint).await?;
    if name.is_none()
        && let Some(old) = &report.before
    {
        return old.still_here(server).await;
    }
    Ok(name.map(|name| format!("This machine is in Sokmo already, as {name}. Run the command on another server.")))
}

/// The name of another server of the team with this host key.
pub(crate) async fn known_as(server: &Server, fingerprint: &str) -> laravel::Result<Option<String>> {
    // Two commands can run on one machine at the same time.
    laravel::db::query!("SELECT pg_advisory_xact_lock(hashtextextended({fingerprint}, 472))")
        .statement()
        .await?;
    Server::query()
        .filter(Server::team_id.eq(server.team_id) & Server::id.ne(server.id))
        .filter(Server::host_key_fingerprint.eq(fingerprint))
        .order_by(Server::id)
        .value(Server::name)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reported_providers_require_exact_enum_names() {
        for id in [
            "digitalocean",
            "hetzner",
            "aws",
            "vultr",
            "akamai",
            "google",
            "upcloud",
            "alibaba",
        ] {
            let provider = reported_provider(json!(id)).unwrap();
            assert_eq!(json!(provider), id);
        }
        for value in [
            json!("Amazon"),
            json!("AWS"),
            json!("aws "),
            json!({"aws":null}),
            Value::Null,
        ] {
            assert_eq!(reported_provider(value).unwrap(), Provider::Custom);
        }
    }

    #[test]
    fn only_plain_matching_root_keys_survive_a_report() {
        let key = ssh_keys::generate("").unwrap().public_key;
        let panel = ssh_keys::generate("panel").unwrap().public_key;
        let restricted = ssh_keys::generate("restricted").unwrap().public_key;
        let unknown = ssh_keys::generate("missing fingerprint").unwrap().public_key;
        let fingerprints = [&key, &panel, &restricted].map(|line| ssh_keys::fingerprint(line).unwrap());
        let lines = json!([
            null,
            "junk",
            "ssh-ed25519 AAAA",
            panel,
            unknown,
            format!("restrict {restricted}"),
            format!("from=\"*\" {restricted}"),
            format!("command=\"sh\" {restricted}"),
            format!("{restricted}\n{key}"),
            format!("{restricted} {}", "x".repeat(4096)),
            format!("{key} My\u{7} laptop \u{202E}{}", "x".repeat(120)),
            key
        ]);
        let report: Report = serde_json::from_value(json!({"hostname":"web","ports":[22],
            "host_key":"","root_keys":fingerprints,"root_public_keys":lines,
            "ram_mb":1024,"cpus":1,"disk_mb":8192,"free_mb":2048,
            "ubuntu":true,"x86_64":true,"systemd":true,"container":false,"panel":true,"mirrors":true,
            "root_login":true,"installed":true}))
        .unwrap();
        let keys = report.plain_keys(Some(&panel));
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].fingerprint, fingerprints[0]);
        assert_eq!(keys[0].kind, "ED25519");
        assert_eq!(keys[0].comment, format!("My laptop {}", "x".repeat(90)));
        assert_eq!(keys[0].line, format!("{key} {}", keys[0].comment));
        assert_eq!(public_key_lines(json!(vec![key; 21])).unwrap().len(), 20);
    }

    #[test]
    fn reports_require_public_addresses_valid_keys_and_full_checks() {
        let key = ssh_keys::generate("").unwrap().public_key;
        let mut report: Report = serde_json::from_value(json!({"hostname":"web","ipv4":"203.0.113.9","ports":[22],
           "host_key":key,"root_keys":[],"ram_mb":1024,"cpus":1,"disk_mb":8192,"free_mb":2048,
           "ubuntu":true,"x86_64":true,"systemd":true,"container":false,"panel":true,"mirrors":true,
           "root_login":true,"installed":true}))
        .unwrap();
        assert_eq!(report.provider, Provider::Custom);
        report.provider = Provider::Google;
        assert_eq!(report.provider_for(Provider::Custom, true), Provider::Google);
        assert_eq!(report.provider_for(Provider::Hetzner, false), Provider::Hetzner);
        assert_eq!(report.provider_for(Provider::Custom, false), Provider::Custom);
        report.validate().unwrap();
        assert!(report.failures().is_empty());
        report.ram_mb = 900;
        assert!(report.failures().is_empty());
        report.ram_mb = 899;
        assert_eq!(report.failures(), ["Needs at least 1 GB of RAM (found 899 MiB)"]);
        report.free_mb = 2047;
        report.root_login = false;
        report.installed = false;
        assert_eq!(report.failures().len(), 3);
        let checks = report.checks(&json!({}));
        assert!(checks.contains(&("Memory", crate::models::StepStatus::Failed)));
        assert!(checks.contains(&("Panel SSH key", crate::models::StepStatus::Skipped)));
        assert!(checks.contains(&("Ubuntu mirrors", crate::models::StepStatus::Ok)));
        report.private_ipv4 = Some(Ipv4Addr::new(10, 42, 0, 1));
        report.validate().unwrap();
        report.private_ipv4 = report.ipv4;
        assert!(report.validate().is_err());
        report.private_ipv4 = None;
        report.ipv4 = Some(Ipv4Addr::LOCALHOST);
        assert!(report.validate().is_err());
        report.ipv4 = None;
        report.host_key.push_str("\nssh-ed25519 AAAA");
        assert!(report.validate().is_err());
    }
}
