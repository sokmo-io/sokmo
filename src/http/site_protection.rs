//! What the Protection pages show: one site, and all sites of a team. Addresses of visitors are only in
//! [`crate::actions::protection_seen`], and never here.

use std::collections::{BTreeMap, HashMap};

use laravel::db;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp};
use serde::{Deserialize, Serialize};
use sokmo_engine::protection::{Check, Files, SIGN_IN_STEPS, SITE_STEPS};

use crate::actions::protection_sums;
use crate::actions::site_arrival::Behind;
use crate::actions::site_protection::{self, FilesNeed, Known, Need, WATCH_DAYS};
use crate::models::{
    AllowedWhat, ProtectionAlert, ProtectionCheck, ProtectionMode, ProtectionNeed, Provider, Runtime, Site,
    SiteProtectionDay, WebServer,
};

/// Eight days: seven of Watch, and today.
const DAYS_SHOWN: i64 = 8;
const PER_PAGE: u64 = 50;
/// So many sites are named, and the others counted.
const NAMED: u64 = 3;

#[derive(Serialize)]
pub struct SiteProtection {
    mode: ProtectionMode,
    since: Timestamp,
    web_server: WebServer,
    /// What its server lacks. Then only Off can be chosen.
    #[serde(skip_serializing_if = "Option::is_none")]
    needs_agent: Option<String>,
    /// Off was chosen, and the server has not taken it yet.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    off_waits: bool,
    /// Sokmo went back to an older copy of itself, so these settings wait until a person sends them.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    held: bool,
    watch: Option<Watch>,
    scanners: Scanners,
    limits: Limits,
    uploads: Uploads,
    hours: Vec<HourRow>,
    counted_at: Option<Timestamp>,
    allowed: Vec<Allowed>,
    alert: Option<Alert>,
}

#[derive(Serialize)]
struct Watch {
    started_at: Timestamp,
    ends_at: Timestamp,
    over: bool,
}

#[derive(Serialize)]
struct Scanners {
    on: bool,
    /// The app has these itself, so nobody is refused there.
    has: Vec<Check>,
    /// The code was not read yet. Until then only secret files are refused.
    unread: bool,
}

#[derive(Serialize)]
struct Limits {
    on: bool,
    needs: Option<Need>,
    behind: Option<Behind>,
    sign_in: SignIn,
    site: WholeSite,
}

#[derive(Serialize)]
struct SignIn {
    on: bool,
    path: String,
    per_minute: u32,
    steps: [u32; 8],
    only_watches: bool,
    unseen: Option<&'static str>,
}

#[derive(Serialize)]
struct WholeSite {
    on: bool,
    per_minute: u32,
    steps: [u32; 8],
}

/// The files of visitors.
#[derive(Serialize)]
struct Uploads {
    on: bool,
    arrive: Arrive,
    open: Open,
}

#[derive(Serialize)]
struct Arrive {
    on: bool,
    /// Why nobody can look at them.
    needs: Option<FilesNeed>,
}

#[derive(Serialize)]
struct Open {
    on: bool,
}

/// The files that the app got.
#[derive(Serialize)]
struct FilesRow {
    reached: u64,
    scripts: u64,
    unchecked: u64,
    at_least: bool,
}

impl From<Files> for FilesRow {
    fn from(files: Files) -> Self {
        Self {
            reached: files.reached,
            scripts: files.scripts,
            unchecked: files.unchecked,
            at_least: files.at_least,
        }
    }
}

#[derive(Serialize)]
struct HourRow {
    at: Timestamp,
    /// `None` when nobody counts them.
    through: Option<u64>,
    /// Some of it may be from before the server refused anything.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    only_counted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    files: Option<FilesRow>,
    /// The server counted something that this panel did not know.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    unknown: bool,
    #[serde(flatten)]
    refused: BTreeMap<&'static str, u64>,
}

#[derive(Serialize)]
struct Allowed {
    id: Uuid,
    what: AllowedWhat,
    /// `None` for the address of a visitor, when whoever asks may not see it.
    value: Option<String>,
    check: ProtectionCheck,
    by: String,
    at: Timestamp,
}

#[derive(Serialize)]
struct Alert {
    check: Check,
    since: Timestamp,
    refused: u64,
    addresses: u64,
    before: u64,
    before_days: u64,
}

impl From<&ProtectionAlert> for Alert {
    fn from(alert: &ProtectionAlert) -> Self {
        Self {
            check: alert.check,
            since: alert.since,
            refused: alert.refused,
            addresses: alert.addresses,
            before: alert.before,
            before_days: alert.before_days,
        }
    }
}

impl SiteProtection {
    /// `site` has its server. `None` when that server cannot protect it, and never heard that it should.
    /// Only people who `may_manage` the site get the addresses that somebody allowed.
    pub async fn load(site: &Site, may_manage: bool) -> laravel::Result<Option<Self>> {
        if site_protection::shown_mode(site, &site.server).is_none() {
            return Ok(None);
        }
        let known = Known::load(site.id).await?;
        let days = SiteProtectionDay::query()
            .filter(SiteProtectionDay::site_id.eq(site.id))
            .filter(SiteProtectionDay::day.ge(protection_sums::first_day(DAYS_SHOWN)?))
            .order_by(SiteProtectionDay::day)
            .get()
            .await?;
        let now = laravel::now().timestamp();
        let settings = &site.protection.0;
        let need = site_protection::need(site, &site.server);
        let watch = site
            .protection_watch_ends_at
            .filter(|_| site.protection_mode == ProtectionMode::Watch);
        let alert = site.protection_alert.as_ref();
        let pages = site_protection::live_pages(site);
        Ok(Some(Self {
            mode: site.protection_mode,
            since: site.protection_since.unwrap_or(site.created_at),
            web_server: site.server.web_server,
            needs_agent: site_protection::lacks(&site.server),
            off_waits: site_protection::off_waits(site),
            held: site.protection_held,
            watch: watch.map(|ends_at| Watch {
                started_at: site
                    .protection_since
                    .unwrap_or_else(|| ends_at.minus(WATCH_DAYS.days())),
                ends_at,
                over: ends_at <= now,
            }),
            scanners: Scanners {
                on: settings.scanners,
                has: pages.unwrap_or_default().to_vec(),
                unread: pages.is_none(),
            },
            limits: Limits {
                on: settings.limits,
                needs: need.map(|(need, _)| need),
                behind: need.and_then(|(_, behind)| behind),
                sign_in: SignIn {
                    on: settings.sign_in.on,
                    path: settings.sign_in.path.clone(),
                    per_minute: settings.sign_in.per_minute,
                    steps: SIGN_IN_STEPS,
                    only_watches: settings.sign_in.only_watches,
                    unseen: site_protection::live_code(site)
                        .is_some_and(|code| code.livewire)
                        .then_some("livewire"),
                },
                site: WholeSite {
                    on: settings.site.on,
                    per_minute: settings.site.per_minute,
                    steps: SITE_STEPS,
                },
            },
            uploads: Uploads {
                on: settings.uploads.on,
                arrive: Arrive {
                    on: settings.uploads.arrive,
                    needs: site_protection::files_need(site),
                },
                open: Open {
                    on: settings.uploads.open,
                },
            },
            hours: hours(site, &days),
            counted_at: site.protection_counted_at,
            allowed: known
                .allowed
                .into_iter()
                .map(|one| Allowed {
                    id: one.public_id,
                    what: one.what,
                    value: (may_manage || one.what != AllowedWhat::Address).then_some(one.value),
                    check: one.check_name,
                    by: one.by_name,
                    at: one.created_at,
                })
                .collect(),
            alert: alert
                .filter(|_| site.protection_needs == Some(ProtectionNeed::Alert))
                .map(|alert| Alert::from(&*alert.0)),
        }))
    }
}

fn hours(site: &Site, days: &[SiteProtectionDay]) -> Vec<HourRow> {
    let hours = days.iter().flat_map(|day| day.hours.iter());
    hours
        .filter_map(|(at, hour)| {
            Some(HourRow {
                at: Timestamp::from_second(i64::try_from(*at).ok()?).ok()?,
                through: match site.runtime {
                    Runtime::Php => Some(hour.through.unwrap_or(0)),
                    Runtime::Rust | Runtime::Go | Runtime::Unknown => None,
                },
                only_counted: site_protection::only_counted(site, *at, hour),
                files: hour.files.map(FilesRow::from),
                unknown: hour.unknown,
                refused: hour
                    .refused
                    .iter()
                    .map(|(check, count)| (check.as_str(), *count))
                    .collect(),
            })
        })
        .collect()
}

/// What a site has, for the page of all sites. An Off that its server has not taken yet is not called Off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum Listed {
    On,
    Watch,
    Off,
    OffWaits,
}

impl Listed {
    const ALL: [Self; 4] = [Self::On, Self::Watch, Self::Off, Self::OffWaits];

    fn of(site: &Site, mode: ProtectionMode) -> Self {
        match mode {
            ProtectionMode::On => Self::On,
            ProtectionMode::Watch => Self::Watch,
            ProtectionMode::Off if site_protection::off_waits(site) => Self::OffWaits,
            ProtectionMode::Off => Self::Off,
        }
    }
}

/// What the page of all sites lists.
#[laravel::query]
pub struct Filter {
    mode: Option<Listed>,
    needs: Option<NeedsFilter>,
    #[default = 1]
    page: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum NeedsFilter {
    Alerts,
    ToLookAt,
    Ready,
}

impl NeedsFilter {
    fn saved(self) -> ProtectionNeed {
        match self {
            Self::Alerts => ProtectionNeed::Alert,
            Self::ToLookAt => ProtectionNeed::Look,
            Self::Ready => ProtectionNeed::Ready,
        }
    }
}

/// All sites of a team. Every number comes from the rows of the sites, so 400 sites cost as much as one.
#[derive(Serialize)]
pub struct TeamProtection {
    pub counts: HashMap<Listed, i64>,
    pub needs: Needs,
    /// Their settings wait until a person sends them, after a restore of the panel.
    pub held: i64,
    pub sites: SiteList,
    /// The only site, for whoever has just one.
    pub only: Option<OnlySite>,
}

#[derive(Serialize)]
pub struct Needs {
    alerts: Some3<AlertRow>,
    to_look_at: Some3<SiteName>,
    ready: Some3<SiteName>,
}

/// The first three, and how many there are.
#[derive(Serialize)]
struct Some3<T> {
    total: i64,
    sites: Vec<T>,
}

#[derive(Serialize)]
struct SiteName {
    id: Uuid,
    name: String,
    domain: String,
}

impl From<&Site> for SiteName {
    fn from(site: &Site) -> Self {
        Self {
            id: site.public_id,
            name: site.name.clone(),
            domain: site.domain.clone(),
        }
    }
}

#[derive(Serialize)]
struct AlertRow {
    site: SiteName,
    check: Check,
    refused: u64,
    before: u64,
    before_days: u64,
}

#[derive(Serialize)]
pub struct SiteList {
    rows: Vec<SiteRow>,
    page: u64,
    pages: u64,
}

#[derive(Serialize)]
struct SiteRow {
    #[serde(flatten)]
    site: SiteName,
    /// `None` when its tab is not there, because its server cannot protect it.
    mode: Option<Listed>,
    server: ServerName,
}

#[derive(Serialize)]
struct ServerName {
    name: String,
    provider: Provider,
}

#[derive(Serialize)]
pub struct OnlySite {
    site: OnlySiteName,
    protection: Option<SiteProtection>,
}

#[derive(Serialize)]
struct OnlySiteName {
    id: Uuid,
    name: String,
    runtime: Runtime,
    favicon_url: Option<String>,
}

#[derive(db::FromRow)]
struct Counted {
    mode: Listed,
    needs: Option<ProtectionNeed>,
    held: bool,
    sites: i64,
}

impl TeamProtection {
    pub async fn load(team_id: u64, may_manage: bool, filter: &Filter) -> laravel::Result<Self> {
        let team = i64::try_from(team_id)?;
        // As `site_protection::off_waits` has it.
        let counted: Vec<Counted> = db::query!(
            "SELECT CASE WHEN protection_mode = 'off' AND (protection_unsure OR protection_sent->>'mode' <> 'off')
                    THEN 'off_waits' ELSE protection_mode END AS mode,
                protection_needs AS needs, protection_held AS held, COUNT(*) AS sites FROM sites
             WHERE team_id = {team} AND removing_at IS NULL GROUP BY 1, 2, 3"
        )
        .select_as()
        .await?;
        let sum =
            |of: &dyn Fn(&Counted) -> bool| -> i64 { counted.iter().filter(|row| of(row)).map(|row| row.sites).sum() };
        let in_mode = |mode: Listed| sum(&|row| row.mode == mode);
        let in_need = |need: ProtectionNeed| sum(&|row| row.needs == Some(need));
        let all = sum(&|_| true);

        let alerts = first_of(team_id, ProtectionNeed::Alert).await?;
        let rows = alerts.iter().filter_map(|site| {
            let alert = site.protection_alert.as_ref()?;
            Some(AlertRow {
                site: SiteName::from(site),
                check: alert.check,
                refused: alert.refused,
                before: alert.before,
                before_days: alert.before_days,
            })
        });
        let needs = Needs {
            alerts: Some3 {
                total: in_need(ProtectionNeed::Alert),
                sites: rows.collect(),
            },
            to_look_at: Some3 {
                total: in_need(ProtectionNeed::Look),
                sites: names(&first_of(team_id, ProtectionNeed::Look).await?),
            },
            ready: Some3 {
                total: in_need(ProtectionNeed::Ready),
                sites: names(&first_of(team_id, ProtectionNeed::Ready).await?),
            },
        };
        let listed = sum(&|row| {
            filter.mode.is_none_or(|mode| row.mode == mode)
                && filter.needs.is_none_or(|needs| row.needs == Some(needs.saved()))
        });
        Ok(Self {
            counts: Listed::ALL.into_iter().map(|mode| (mode, in_mode(mode))).collect(),
            needs,
            held: sum(&|row| row.held),
            sites: SiteList::load(team_id, filter, u64::try_from(listed)?).await?,
            only: if all == 1 {
                OnlySite::load(team_id, may_manage).await?
            } else {
                None
            },
        })
    }
}

fn sites_of(team_id: u64) -> db::Builder<Site> {
    Site::query()
        .filter(Site::team_id.eq(team_id) & Site::removing_at.is_null())
        .order_by(Site::name)
        .order_by(Site::id)
}

async fn first_of(team_id: u64, need: ProtectionNeed) -> laravel::Result<Vec<Site>> {
    sites_of(team_id)
        .filter(Site::protection_needs.eq(need))
        .limit(NAMED)
        .get()
        .await
}

fn names(sites: &[Site]) -> Vec<SiteName> {
    sites.iter().map(SiteName::from).collect()
}

impl SiteList {
    async fn load(team_id: u64, filter: &Filter, total: u64) -> laravel::Result<Self> {
        let pages = total.div_ceil(PER_PAGE).max(1);
        let page = filter.page.clamp(1, pages);
        let mut sites = sites_of(team_id);
        if let Some(mode) = filter.mode {
            let waits = || db::raw!("coalesce(protection_unsure OR protection_sent->>'mode' <> 'off', false)");
            sites = match mode {
                Listed::On => sites.filter(Site::protection_mode.eq(ProtectionMode::On)),
                Listed::Watch => sites.filter(Site::protection_mode.eq(ProtectionMode::Watch)),
                Listed::Off => sites.filter(Site::protection_mode.eq(ProtectionMode::Off) & !waits()),
                Listed::OffWaits => sites.filter(Site::protection_mode.eq(ProtectionMode::Off) & waits()),
            };
        }
        if let Some(needs) = filter.needs {
            sites = sites.filter(Site::protection_needs.eq(needs.saved()));
        }
        let sites = sites
            .with(Site::server)
            .limit(PER_PAGE)
            .offset((page - 1) * PER_PAGE)
            .get()
            .await?;
        let rows = sites.iter().map(|site| SiteRow {
            site: SiteName::from(site),
            mode: site_protection::shown_mode(site, &site.server).map(|mode| Listed::of(site, mode)),
            server: ServerName {
                name: site.server.name.clone(),
                provider: site.server.provider.clone(),
            },
        });
        Ok(Self {
            rows: rows.collect(),
            page,
            pages,
        })
    }
}

impl OnlySite {
    async fn load(team_id: u64, may_manage: bool) -> laravel::Result<Option<Self>> {
        let site = sites_of(team_id)
            .with((Site::server, Site::favicon_version))
            .first()
            .await?;
        let Some(site) = site else { return Ok(None) };
        Ok(Some(Self {
            site: OnlySiteName {
                id: site.public_id,
                name: site.name.clone(),
                runtime: site.runtime,
                favicon_url: site.favicon_url(),
            },
            protection: SiteProtection::load(&site, may_manage).await?,
        }))
    }
}
