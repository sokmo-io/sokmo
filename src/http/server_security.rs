//! What the Security pages show. Who may not manage the server reads how many things there are, and
//! never which.

use std::collections::{BTreeMap, HashMap, HashSet};

use laravel::db::{self, Json};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;
use sokmo_engine::security::{Check, Checked, Finding, Group, Kind, Needs, Page, Seen, Source, State, Step};

use crate::actions::security::{self, Look, Since, agent_needed, covers, kind_key};
use crate::models::{SecurityAcceptance, Server, ServerRole, ServerSecurity, Site};

/// From here on, things of one kind stand together.
const TOGETHER_FROM: usize = 3;
/// Up to so many servers stand on the page of all servers with what was seen.
const FEW_SERVERS: usize = 4;
/// The picture names so many, and counts the others.
const NAMED: usize = 4;

#[derive(Serialize)]
pub struct SecurityReport {
    /// `None` when the server's agent can answer, else the version it needs.
    agent_needed: Option<String>,
    looked_at: Option<Timestamp>,
    /// The first look, before which nobody knows how it was.
    watched_since: Option<Timestamp>,
    /// A person asked, and the server has not answered yet.
    looking: bool,
    /// The last try that got no answer, while the answer on the page is from before.
    failed_at: Option<Timestamp>,
    /// The answer is too old to call anything fine.
    old: bool,
    /// How many things there are to look at.
    count: usize,
    /// How many checks could not be read.
    unread: usize,
    /// Only for a person who may manage the server.
    detail: Option<Detail>,
}

#[derive(Serialize)]
struct Detail {
    checks: Vec<CheckRow>,
    things: Vec<Thing>,
    accepted: Vec<AcceptedRow>,
    picture: Picture,
}

/// How a check stands for the team.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    Fine,
    Look,
    /// Everything it found is accepted.
    Accepted,
    NotRead,
    DoesNotApply,
}

impl Standing {
    fn of(checked: &Checked, accepted: &[SecurityAcceptance]) -> Self {
        match checked.state {
            State::Fine => Self::Fine,
            State::NotRead => Self::NotRead,
            State::DoesNotApply => Self::DoesNotApply,
            State::Look if open(checked, accepted).next().is_none() => Self::Accepted,
            State::Look => Self::Look,
        }
    }

    /// What a group of checks says: the one that needs a person most.
    fn rank(self) -> u8 {
        match self {
            Self::DoesNotApply => 0,
            Self::Fine => 1,
            Self::Accepted => 2,
            Self::NotRead => 3,
            Self::Look => 4,
        }
    }
}

fn open<'a>(checked: &'a Checked, accepted: &'a [SecurityAcceptance]) -> impl Iterator<Item = &'a Finding> {
    checked
        .findings
        .iter()
        .filter(|finding| !accepted.iter().any(|accepted| covers(accepted, finding)))
}

/// What stands on the page as one thing.
fn together<'a>(checked: &'a Checked, accepted: &'a [SecurityAcceptance]) -> Vec<Vec<&'a Finding>> {
    let mut kinds: Vec<Vec<&Finding>> = Vec::new();
    for finding in open(checked, accepted) {
        match kinds.iter_mut().find(|kind| kind[0].kind == finding.kind) {
            Some(kind) => kind.push(finding),
            None => kinds.push(vec![finding]),
        }
    }
    kinds
        .into_iter()
        .flat_map(|kind| {
            if kind.len() < TOGETHER_FROM {
                kind.into_iter().map(|one| vec![one]).collect()
            } else {
                vec![kind]
            }
        })
        .collect()
}

pub fn count(checks: &[Checked], accepted: &[SecurityAcceptance]) -> usize {
    checks.iter().map(|checked| together(checked, accepted).len()).sum()
}

#[derive(Serialize)]
struct SeenRow {
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    at: Option<Timestamp>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    code: bool,
}

fn moment(at: i64) -> Option<Timestamp> {
    Timestamp::from_second(at).ok()
}

impl From<&Seen> for SeenRow {
    fn from(seen: &Seen) -> Self {
        Self {
            text: seen.text.clone(),
            at: seen.at.and_then(moment),
            code: seen.code,
        }
    }
}

#[derive(Serialize)]
struct SinceRow {
    at: Timestamp,
    /// The first look saw it already.
    first: bool,
}

impl SinceRow {
    fn of(since: Option<Since>) -> Option<Self> {
        let since = since?;
        Some(Self {
            at: moment(since.at)?,
            first: since.first,
        })
    }
}

#[derive(Serialize)]
struct CheckRow {
    key: &'static str,
    group: Group,
    title: &'static str,
    why: &'static str,
    sources: &'static [Source],
    state: Standing,
    fact: Option<SeenRow>,
    since: Option<SinceRow>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
enum StepRow {
    Open { href: String, label: &'static str },
    Run { say: String, command: String },
}

impl StepRow {
    fn of(step: &Step, server: Uuid, sites: &HashMap<u64, Uuid>) -> Self {
        let (page, site) = match step {
            Step::Run { say, command } => {
                return Self::Run {
                    say: say.clone(),
                    command: command.clone(),
                };
            }
            Step::Open { page, site } => (page, site.and_then(|site| sites.get(&site))),
        };
        let place = match site {
            Some(site) => format!("/sites/{site}"),
            None => format!("/servers/{server}"),
        };
        let (href, label) = match page {
            Page::Updates => (format!("{place}/updates"), "Open Updates"),
            Page::Backups => (format!("{place}/backups"), "Open Backups"),
            Page::Databases => (format!("{place}/databases"), "Open Databases"),
            Page::SiteEnvironment => (format!("{place}/environment"), "Open Environment"),
            Page::SiteDomains => (format!("{place}/settings"), "Open Settings"),
            Page::SitePhp => (format!("{place}/php"), "Open PHP"),
            Page::NewServer => ("/servers/create".to_owned(), "Add a server"),
        };
        Self::Open { href, label }
    }
}

/// One thing to look at, or several of one kind.
#[derive(Serialize)]
struct Thing {
    check: &'static str,
    group: Group,
    kind: Kind,
    title: String,
    why: String,
    sources: &'static [Source],
    since: Option<SinceRow>,
    /// The same for all of them, or `None` when each has its own.
    step: Option<StepRow>,
    items: Vec<Item>,
}

#[derive(Serialize)]
struct Item {
    subject: String,
    label: String,
    seen: Vec<SeenRow>,
    step: StepRow,
}

#[derive(Serialize)]
struct AcceptedRow {
    id: Uuid,
    group: Option<Group>,
    title: String,
    reason: String,
    by: String,
    at: Timestamp,
    until: Timestamp,
    /// The last look still saw it.
    there: bool,
}

/// What stands in the picture of the server.
#[derive(Serialize)]
struct Picture {
    web: bool,
    ssh_port: i32,
    groups: BTreeMap<Group, Standing>,
    /// Ports that are open besides those that the server needs.
    ports: Vec<PortRow>,
    more_ports: usize,
    sites: Vec<PictureSite>,
    sites_total: usize,
    people: Vec<Person>,
    people_total: usize,
    /// Such as `Ubuntu 24.04`, without the versions of PHP that no site uses.
    programs: Vec<String>,
    updated_at: Option<Timestamp>,
    backup_at: Option<Timestamp>,
    tested_at: Option<Timestamp>,
    /// No site has a database, so there is nothing to back up.
    backups: bool,
}

#[derive(Serialize)]
struct PortRow {
    port: String,
    accepted: bool,
}

#[derive(Serialize)]
struct PictureSite {
    name: String,
    favicon_url: Option<String>,
}

#[derive(Serialize)]
struct Person {
    name: String,
    used_at: Option<Timestamp>,
}

const GROUPS: [Group; 5] = [Group::SignIn, Group::Network, Group::Updates, Group::Sites, Group::Data];

fn groups(checks: &[Checked], accepted: &[SecurityAcceptance]) -> BTreeMap<Group, Standing> {
    GROUPS
        .into_iter()
        .map(|group| {
            let standing = checks
                .iter()
                .filter(|checked| checked.check.group() == group)
                .map(|checked| Standing::of(checked, accepted))
                .max_by_key(|standing| standing.rank());
            (group, standing.unwrap_or(Standing::DoesNotApply))
        })
        .collect()
}

impl SecurityReport {
    pub async fn of(server: &Server, can_manage: bool) -> laravel::Result<Self> {
        let row = security::row_of(server.id).await?;
        let judged = match &row {
            Some(row) => Box::pin(security::fresh(server, row)).await?,
            None => None,
        };
        let accepted = security::accepted(&[server.id]).await?;
        let mut report = Self {
            agent_needed: (!security::supported(server)).then(agent_needed),
            looked_at: None,
            watched_since: row.as_ref().map(|row| row.created_at),
            looking: row.as_ref().is_some_and(security::looking),
            failed_at: row.as_ref().and_then(|row| row.asked_at),
            old: false,
            count: 0,
            unread: 0,
            detail: None,
        };
        if let Some((look, needs)) = judged {
            report.looked_at = Some(look.looked_at);
            report.failed_at = look.failed_at;
            report.old = look.old();
            report.count = count(&look.checks, &accepted);
            report.unread = look
                .checks
                .iter()
                .filter(|checked| checked.state == State::NotRead)
                .count();
            if can_manage {
                report.detail = Some(Detail::of(server, &look, &needs, &accepted).await?);
            }
        }
        Ok(report)
    }
}

impl SecurityReport {
    /// `None` while nobody knows.
    pub fn known_count(&self) -> Option<usize> {
        self.looked_at.map(|_| self.count)
    }
}

impl SecurityReport {
    pub fn for_agent(self, server_id: i64) -> sokmo_mcp::ServerSecurity {
        let time = |at: Timestamp| at.to_string();
        let (mut things, mut accepted, mut fine) = (None, None, None);
        if let Some(detail) = self.detail {
            things = Some(detail.things.into_iter().map(Thing::for_agent).collect());
            accepted = Some(
                detail
                    .accepted
                    .into_iter()
                    .map(|row| sokmo_mcp::SecurityAccepted {
                        title: row.title,
                        reason: row.reason,
                        by: row.by,
                        until: time(row.until),
                    })
                    .collect(),
            );
            fine = Some(
                detail
                    .checks
                    .iter()
                    .filter(|check| check.state == Standing::Fine && !self.old)
                    .map(|check| check.title.to_owned())
                    .collect(),
            );
        }
        sokmo_mcp::ServerSecurity {
            server_id,
            looked_at: self.looked_at.map(time),
            old: self.old,
            agent_needed: self.agent_needed,
            to_look_at: self.count,
            not_read: self.unread,
            things,
            accepted,
            fine,
        }
    }
}

impl Detail {
    async fn of(server: &Server, look: &Look, needs: &Needs, accepted: &[SecurityAcceptance]) -> laravel::Result<Self> {
        let sites = site_ids(&look.checks).await?;
        let things = look
            .checks
            .iter()
            .flat_map(|checked| {
                together(checked, accepted)
                    .into_iter()
                    .map(|findings| Thing::of(checked.check, &findings, look, server, &sites))
            })
            .collect();
        Ok(Self {
            things,
            checks: look
                .checks
                .iter()
                .map(|checked| CheckRow {
                    key: checked.check.key(),
                    group: checked.check.group(),
                    title: checked.check.title(),
                    why: checked.check.why(),
                    sources: checked.check.sources(),
                    state: Standing::of(checked, accepted),
                    fact: checked.fact.as_ref().map(SeenRow::from),
                    since: SinceRow::of(look.memory.check(checked.check)),
                })
                .collect(),
            accepted: accepted.iter().map(|row| AcceptedRow::of(row, &look.checks)).collect(),
            picture: Picture::of(server, look, needs, accepted).await?,
        })
    }
}

/// The IDs for URLs of the sites that a step leads to.
async fn site_ids(checks: &[Checked]) -> laravel::Result<HashMap<u64, Uuid>> {
    let ids: HashSet<u64> = checks
        .iter()
        .flat_map(|checked| &checked.findings)
        .filter_map(|finding| match finding.step {
            Step::Open { site, .. } => site,
            Step::Run { .. } => None,
        })
        .collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let sites = Site::query().filter(Site::id.is_in(ids)).get().await?;
    Ok(sites.into_iter().map(|site| (site.id, site.public_id)).collect())
}

impl Thing {
    fn for_agent(self) -> sokmo_mcp::SecurityThing {
        let mut steps: Vec<String> = Vec::new();
        for item in &self.items {
            let step = match &item.step {
                StepRow::Open { href, label } => format!("{label} in the panel: {href}"),
                StepRow::Run { say, command } => format!("{say} {command}"),
            };
            if !steps.contains(&step) {
                steps.push(step);
            }
        }
        let many = self.items.len() > 1;
        sokmo_mcp::SecurityThing {
            check: self.check.to_owned(),
            title: self.title,
            why: self.why,
            seen_first: self.since.as_ref().is_some_and(|since| since.first),
            since: self.since.map(|since| since.at.to_string()),
            seen: self
                .items
                .iter()
                .flat_map(|item| {
                    item.seen.iter().map(move |seen| {
                        let at = seen.at.map(|at| format!(" {at}")).unwrap_or_default();
                        if many {
                            format!("{}: {}{at}", item.label, seen.text)
                        } else {
                            format!("{}{at}", seen.text)
                        }
                    })
                })
                .collect(),
            steps,
            sources: self
                .sources
                .iter()
                .map(|source| format!("{}: {}", source.name, source.url))
                .collect(),
        }
    }

    fn of(check: Check, findings: &[&Finding], look: &Look, server: &Server, sites: &HashMap<u64, Uuid>) -> Self {
        let first = findings[0];
        let items: Vec<Item> = findings
            .iter()
            .map(|finding| Item {
                subject: finding.subject.clone(),
                label: finding.label.clone(),
                seen: finding.seen.iter().map(SeenRow::from).collect(),
                step: StepRow::of(&finding.step, server.public_id, sites),
            })
            .collect();
        let step = items[0].step.clone();
        Self {
            check: check.key(),
            group: check.group(),
            kind: first.kind,
            title: title_of(findings),
            why: first
                .note
                .clone()
                .filter(|_| findings.iter().all(|finding| finding.note == first.note))
                .unwrap_or_else(|| check.why().to_owned()),
            sources: check.sources(),
            since: SinceRow::of(
                findings
                    .iter()
                    .filter_map(|finding| look.memory.finding(check, finding))
                    .min_by_key(|since| since.at),
            ),
            step: items.iter().all(|item| item.step == step).then_some(step),
            items,
        }
    }
}

fn title_of(findings: &[&Finding]) -> String {
    match findings {
        [one] => one.title.clone(),
        many => many[0].kind.many(many.len()),
    }
}

impl AcceptedRow {
    fn of(row: &SecurityAcceptance, checks: &[Checked]) -> Self {
        let seen = checks
            .iter()
            .find(|checked| checked.findings.iter().any(|finding| covers(row, finding)));
        Self {
            id: row.public_id,
            group: seen.map(|checked| checked.check.group()),
            title: row.title.clone(),
            reason: row.reason.clone(),
            by: row.user_name.clone(),
            at: row.created_at,
            until: row.until,
            there: seen.is_some(),
        }
    }
}

impl Picture {
    async fn of(server: &Server, look: &Look, needs: &Needs, accepted: &[SecurityAcceptance]) -> laravel::Result<Self> {
        let ports: Vec<PortRow> = look
            .checks
            .iter()
            .flat_map(|checked| &checked.findings)
            .filter(|finding| matches!(finding.kind, Kind::OpenPort | Kind::DatabaseOpen))
            .map(|finding| PortRow {
                port: finding.label.clone(),
                accepted: accepted.iter().any(|accepted| covers(accepted, finding)),
            })
            .collect();
        let sites = Site::query()
            .filter(Site::id.is_in(needs.sites.iter().take(NAMED).map(|site| site.id)))
            .with(Site::favicon_version)
            .order_by(Site::id.asc())
            .get()
            .await?;
        let people = people(look, needs);
        let mut programs: Vec<String> = Vec::new();
        for version in &needs.versions {
            if !programs.contains(&version.name) {
                programs.push(version.name.clone());
            }
        }
        if needs.web {
            programs.insert(1.min(programs.len()), server.web_server.engine()?.name().to_owned());
        }
        let latest = |at: fn(&sokmo_engine::security::SiteBackup) -> Option<i64>| {
            needs.backups.iter().filter_map(at).max().and_then(moment)
        };
        Ok(Self {
            web: needs.web,
            ssh_port: server.ssh_port,
            groups: groups(&look.checks, accepted),
            more_ports: ports.len().saturating_sub(NAMED),
            ports: ports.into_iter().take(NAMED).collect(),
            sites: sites
                .iter()
                .map(|site| PictureSite {
                    name: site.name.clone(),
                    favicon_url: site.favicon_url(),
                })
                .collect(),
            sites_total: needs.sites.len(),
            people_total: people.len(),
            people: people.into_iter().take(NAMED).collect(),
            programs,
            updated_at: needs.updates.last.and_then(moment),
            backup_at: latest(|site| site.last),
            tested_at: latest(|site| site.tested),
            backups: !needs.backups.is_empty(),
        })
    }
}

/// Whose keys open the server, the last one that came first.
fn people(look: &Look, needs: &Needs) -> Vec<Person> {
    let mut people: BTreeMap<String, Option<i64>> = BTreeMap::new();
    for key in look.facts.keys.iter().flatten() {
        if needs.own_key.as_deref() == Some(&*key.fingerprint) {
            continue;
        }
        let name = match needs.keys.get(&key.fingerprint) {
            Some(name) => name.clone(),
            None if key.comment.is_empty() => "No name".to_owned(),
            None => key.comment.clone(),
        };
        let used = look.memory.key_used(&key.fingerprint);
        let last = people.entry(name).or_default();
        *last = (*last).max(used);
    }
    let mut people: Vec<_> = people.into_iter().collect();
    people.sort_by_key(|(_, used)| std::cmp::Reverse(*used));
    people
        .into_iter()
        .map(|(name, used)| Person {
            name,
            used_at: used.and_then(moment),
        })
        .collect()
}

#[derive(db::FromRow)]
struct FleetRow {
    server_id: i64,
    checks: Option<Json<Vec<Checked>>>,
    looked_at: Option<Timestamp>,
}

fn array(ids: &[u64]) -> String {
    let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
    format!("{{{}}}", ids.join(","))
}

/// What the rules said last about each server, without what the servers said.
async fn last_checks(servers: &[u64]) -> laravel::Result<HashMap<u64, (Vec<Checked>, Timestamp)>> {
    let ids = array(servers);
    let rows: Vec<FleetRow> =
        db::query!("SELECT server_id, checks, looked_at FROM server_securities WHERE server_id = ANY({ids}::bigint[])")
            .select_as()
            .await?;
    Ok(rows
        .into_iter()
        .filter_map(|row| Some((u64::try_from(row.server_id).ok()?, (row.checks?.0, row.looked_at?))))
        .filter(|(_, (checks, _))| !checks.is_empty())
        .collect())
}

async fn sites_of(servers: &[u64]) -> laravel::Result<HashMap<u64, usize>> {
    let ids = array(servers);
    let rows: Vec<(i64, i64)> =
        db::query!("SELECT server_id, count(*) FROM sites WHERE server_id = ANY({ids}::bigint[]) GROUP BY server_id")
            .select_as()
            .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(server, sites)| Some((u64::try_from(server).ok()?, usize::try_from(sites).ok()?)))
        .collect())
}

/// How many things a server's menu names. `None` while nobody knows.
pub async fn count_of(server: &Server) -> laravel::Result<Option<usize>> {
    let Some((checks, _)) = last_checks(&[server.id]).await?.remove(&server.id) else {
        return Ok(None);
    };
    Ok(Some(count(&checks, &security::accepted(&[server.id]).await?)))
}

/// The page of all servers.
#[derive(Serialize)]
pub struct Fleet {
    servers: Vec<FleetServer>,
    /// The same thing on several servers stands once. Empty for a person who may not manage them.
    things: Vec<FleetThing>,
    agent_needed: String,
}

#[derive(Serialize)]
struct FleetServer {
    id: Uuid,
    name: String,
    provider: crate::models::Provider,
    role: ServerRole,
    sites: usize,
    supported: bool,
    looked_at: Option<Timestamp>,
    old: bool,
    count: usize,
    unread: usize,
    /// Only for a person who may manage it.
    groups: Option<BTreeMap<Group, Standing>>,
    /// The same groups in words, while there are few servers.
    rows: Option<Vec<GroupRow>>,
}

#[derive(Serialize)]
struct GroupRow {
    group: Group,
    state: Standing,
    /// The first thing to look at.
    title: Option<String>,
    fact: Option<SeenRow>,
}

impl GroupRow {
    fn of(group: Group, checks: &[Checked], accepted: &[SecurityAcceptance]) -> Self {
        let mut own = checks.iter().filter(|checked| checked.check.group() == group);
        let (title, more) = {
            let mut titles = own.clone().flat_map(|checked| together(checked, accepted));
            (titles.next(), titles.count())
        };
        Self {
            group,
            state: groups(checks, accepted)[&group],
            title: title.map(|findings| {
                let title = title_of(&findings);
                if more == 0 {
                    title
                } else {
                    format!("{title}, and {more} more")
                }
            }),
            fact: own.find_map(|checked| checked.fact.as_ref()).map(SeenRow::from),
        }
    }
}

#[derive(Serialize)]
struct FleetThing {
    check: &'static str,
    group: Group,
    title: String,
    why: &'static str,
    /// The servers that have it, and how many of it.
    servers: Vec<(Uuid, usize)>,
}

/// One finding: its server, unless two servers can say it of one site, and its subject.
type Which = (Option<u64>, String);

impl Fleet {
    pub async fn of(servers: Vec<Server>, can_manage: bool) -> laravel::Result<Self> {
        let ids: Vec<u64> = servers.iter().map(|server| server.id).collect();
        let mut looks = last_checks(&ids).await?;
        let sites = sites_of(&ids).await?;
        let few = servers.len() <= FEW_SERVERS;
        let mut accepted: HashMap<u64, Vec<SecurityAcceptance>> = HashMap::new();
        for row in security::accepted(&ids).await? {
            accepted.entry(row.server_id).or_default().push(row);
        }
        let mut things: Vec<(Kind, Check, HashMap<Which, String>, FleetThing)> = Vec::new();
        let mut rows = Vec::new();
        for server in servers {
            let accepted = accepted.remove(&server.id).unwrap_or_default();
            let (checks, looked_at) = looks.remove(&server.id).unzip();
            let checks = checks.unwrap_or_default();
            for checked in checks.iter().filter(|_| can_manage) {
                for finding in open(checked, &accepted) {
                    let place = things.iter().position(|(kind, ..)| *kind == finding.kind);
                    let place = place.unwrap_or_else(|| {
                        let thing = FleetThing {
                            check: checked.check.key(),
                            group: checked.check.group(),
                            title: String::new(),
                            why: checked.check.why(),
                            servers: Vec::new(),
                        };
                        things.push((finding.kind, checked.check, HashMap::new(), thing));
                        things.len() - 1
                    });
                    let (_, _, titles, thing) = &mut things[place];
                    // The backups of a site stand on its own server and on the one with its database.
                    let of_a_site = matches!(
                        finding.kind,
                        Kind::NoSchedule | Kind::BackupLate | Kind::OtherDatabase | Kind::NotTested | Kind::TestFailed
                    );
                    let place = (!of_a_site).then_some(server.id);
                    titles.insert((place, finding.subject.clone()), finding.title.clone());
                    match thing.servers.last_mut().filter(|(id, _)| *id == server.public_id) {
                        Some((_, count)) => *count += 1,
                        None => thing.servers.push((server.public_id, 1)),
                    }
                }
            }
            rows.push(FleetServer {
                supported: security::supported(&server),
                old: looked_at.is_some_and(security::too_old),
                looked_at,
                count: count(&checks, &accepted),
                unread: checks.iter().filter(|checked| checked.state == State::NotRead).count(),
                groups: (can_manage && !checks.is_empty()).then(|| groups(&checks, &accepted)),
                rows: (few && can_manage && !checks.is_empty())
                    .then(|| GROUPS.map(|group| GroupRow::of(group, &checks, &accepted)).into()),
                role: server.role,
                sites: sites.get(&server.id).copied().unwrap_or(0),
                id: server.public_id,
                name: server.name,
                provider: server.provider,
            });
        }
        things.sort_by_key(|(_, check, _, thing)| (*check, std::cmp::Reverse(thing.servers.len())));
        Ok(Self {
            servers: rows,
            things: things
                .into_iter()
                .map(|(kind, _, titles, mut thing)| {
                    let all = titles.len();
                    let mut titles: Vec<String> = titles.into_values().collect();
                    titles.sort_unstable();
                    titles.dedup();
                    thing.title = match titles.as_slice() {
                        [one] => one.clone(),
                        _ => kind.many(all),
                    };
                    thing
                })
                .collect(),
            agent_needed: agent_needed(),
        })
    }
}

/// What the last look called these. `None` when one of them is not there, or is accepted already.
pub fn found(row: &ServerSecurity, accepted: &[SecurityAcceptance], kind: &str, subjects: &[String]) -> Option<String> {
    let look = Look::from_row(row)?;
    let findings: Vec<&Finding> = look
        .checks
        .iter()
        .flat_map(|checked| open(checked, accepted))
        .filter(|finding| kind_key(finding.kind) == kind && subjects.contains(&finding.subject))
        .collect();
    (!findings.is_empty() && findings.len() == subjects.len()).then(|| title_of(&findings))
}
