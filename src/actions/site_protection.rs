//! Protection of a site: its web server refuses pages that only scanners ask for, and visitors who send
//! too many requests. This says what a site has and what its server gets. See
//! `docs/decisions/0033-protection.md`.

use std::collections::HashMap;

use laravel::cache;
use laravel::db::Json;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::tz::TimeZone;
use laravel::validation::{InvalidInput, invalid};
use serde::Serialize;
use serde_json::json;
use sokmo_engine::Arrival;
use sokmo_engine::arrival::Network;
use sokmo_engine::protection::{
    self, Check, Hour, MAX_ALLOWED, Mode, PROTECTION_AGENT, Protection, SIGN_IN_STEPS, SITE_STEPS, SignInLimit,
    SiteLimit, Uploads,
};

use super::log_sources::has_agent;
use super::protection_seen;
use super::server_visitors::agent_refusal;
use super::site_arrival::Behind;
use super::site_domains::{self, Domains};
use crate::jobs::ReadLiveCode;
use crate::models::{
    AllowedWhat, AuditLog, CloudflareList, LiveCode, ProtectionCheck, ProtectionMode, ProtectionNeed,
    ProtectionSettings, Release, Runtime, Server, SetupStatus, Site, SiteAppReading, SitePolicy,
    SiteProtectionAllowance, User, WebServer,
};
use crate::services::commands;
use crate::services::remote::{Connection, Remote};
use crate::support::writes::boxed_transaction;

/// How long Watch counts before somebody decides.
pub const WATCH_DAYS: i64 = 7;
const MOST_ADDRESSES: usize = 20;

/// What a person or an agent changes. What is left out stays as it is.
#[laravel::input]
#[derive(Clone, Debug, Default)]
#[validate(authorize(SitePolicy::update, route))]
pub struct Wish {
    pub mode: Option<ProtectionMode>,
    pub scanners: Option<bool>,
    /// The switch over both limits.
    pub limits: Option<bool>,
    pub sign_in: Option<SignInWish>,
    pub site: Option<SiteWish>,
    pub uploads: Option<UploadsWish>,
    /// The answer to a question about this limit: it stays as it is.
    pub keep: Option<ProtectionCheck>,
}

#[laravel::input]
#[derive(Clone, Debug, Default)]
pub struct SignInWish {
    pub on: Option<bool>,
    pub path: Option<String>,
    pub per_minute: Option<u32>,
}

#[laravel::input]
#[derive(Clone, Debug, Default)]
pub struct SiteWish {
    pub on: Option<bool>,
    pub per_minute: Option<u32>,
}

#[laravel::input]
#[derive(Clone, Debug, Default)]
pub struct UploadsWish {
    /// The switch over both.
    pub on: Option<bool>,
    /// Look at files that arrive.
    pub arrive: Option<bool>,
    /// Open files of visitors without scripts.
    pub open: Option<bool>,
}

/// Who or what a check should let through.
#[laravel::input]
#[derive(Clone, Debug)]
#[validate(authorize(SitePolicy::update, route))]
pub struct NewAllowance {
    pub what: AllowedWhat,
    pub check: Option<ProtectionCheck>,
    #[serde(default)]
    pub addresses: Vec<String>,
    pub path: Option<String>,
}

/// How saving ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Saved {
    /// It was so already.
    Same,
    /// The server does not have to know it.
    Kept,
    /// The site was never set up, and its setup takes it.
    Later,
    /// The server is being updated.
    Started,
}

/// Why the limits of a site cannot work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Need {
    /// The web server sees a proxy and not the visitor.
    RealAddress,
    Nginx,
}

/// Why nobody can look at the files that arrive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FilesNeed {
    Php,
    /// The app has a file of its own that PHP loads before each request, and PHP takes one.
    OwnPrepend,
    /// The server cannot keep the file of Sokmo. It goes on trying.
    File,
}

impl FilesNeed {
    pub fn text(self) -> &'static str {
        match self {
            Self::Php => "This check needs a PHP site.",
            Self::OwnPrepend => {
                "Your app loads a file of its own before each request (auto_prepend_file in public/.user.ini). PHP \
                 takes only one, so files are not checked when they arrive."
            }
            Self::File => {
                "The server cannot write the file that checks them, so files are not checked when they arrive. It \
                 tries again every 5 minutes. Look at the free space on the server first."
            }
        }
    }
}

/// The server says it with its numbers, so nobody knows it of a site that is Off.
pub fn files_need(site: &Site) -> Option<FilesNeed> {
    if site.runtime != Runtime::Php {
        return Some(FilesNeed::Php);
    }
    match site.protection_mode {
        ProtectionMode::Off => None,
        _ if site.protection_own_prepend => Some(FilesNeed::OwnPrepend),
        _ => site.protection_no_file.then_some(FilesNeed::File),
    }
}

/// What is known about a site besides its own row.
#[derive(Default)]
pub struct Known {
    pub allowed: Vec<SiteProtectionAllowance>,
}

impl Known {
    pub async fn load(site_id: u64) -> laravel::Result<Self> {
        Ok(Self::of(vec![site_id]).await?.remove(&site_id).unwrap_or_default())
    }

    /// One question, for any number of sites.
    pub async fn of(sites: Vec<u64>) -> laravel::Result<HashMap<u64, Self>> {
        let mut known: HashMap<u64, Self> = HashMap::new();
        let allowed = SiteProtectionAllowance::query()
            .filter(SiteProtectionAllowance::site_id.is_in(sites))
            .order_by(SiteProtectionAllowance::id)
            .get()
            .await?;
        for one in allowed {
            known.entry(one.site_id).or_default().allowed.push(one);
        }
        Ok(known)
    }

    fn networks(&self, check: Check) -> Vec<Network> {
        self.values(AllowedWhat::Address, check)
            .filter_map(|value| Network::parse(value).ok())
            .collect()
    }

    fn values(&self, what: AllowedWhat, check: Check) -> impl Iterator<Item = &str> {
        self.allowed
            .iter()
            .filter(move |one| one.what == what && one.check_name.engine() == check)
            .map(|one| one.value.as_str())
    }
}

/// What is known about the code that is live. `None` until that release was read: another one, such as one
/// whose deploy failed, says nothing about it.
pub fn live_code(site: &Site) -> Option<&LiveCode> {
    let code = site.protection_code.as_ref()?;
    (site.current_release_id == Some(code.release_id)).then_some(&*code.0)
}

/// The kinds of pages that the live app has itself.
pub fn live_pages(site: &Site) -> Option<&[Check]> {
    live_code(site)?.pages.as_deref()
}

/// Whether the server can protect its sites.
pub fn supported(server: &Server) -> bool {
    server.role.can_create_site() && has_agent(server, PROTECTION_AGENT)
}

/// Why the limits cannot work here, and what stands in front when that is the reason.
pub fn need(site: &Site, server: &Server) -> Option<(Need, Option<Behind>)> {
    if server.web_server != WebServer::Nginx {
        return Some((Need::Nginx, None));
    }
    let domains = Domains::of(site);
    let others = domains.others().into_iter().map(|(name, _)| name);
    let behind: Vec<Behind> = std::iter::once(domains.main.clone())
        .chain(others)
        .filter_map(|name| site.behind.get(&name).copied())
        .collect();
    let unnamed = |behind: &Behind| match site.arrival.0 {
        Arrival::Direct => true,
        Arrival::Cloudflare => *behind == Behind::Other,
        // Nobody can know whether the list names everything that stands in front of a proxy.
        Arrival::Proxies(_) => *behind == Behind::Cloudflare,
    };
    let first = behind.into_iter().find(unnamed)?;
    Some((Need::RealAddress, Some(first)))
}

/// What the server of a site should have. Only values that Sokmo read and wrote itself are in it.
pub fn wanted(site: &Site, server: &Server, known: &Known) -> Protection {
    if site.protection_mode == ProtectionMode::Off {
        return Protection::default();
    }
    let settings = &site.protection.0;
    let mut pages = Vec::new();
    if settings.scanners {
        pages.extend(Check::PAGES.into_iter().filter(|kind| {
            let allowed = known.values(AllowedWhat::Pages, *kind).next().is_some();
            // Until the code was read, a page that the app may have goes on.
            let free = live_pages(site).is_some_and(|has| !has.contains(kind));
            *kind == Check::SecretFiles || (free && !allowed)
        }));
    }
    let limits = settings.limits && need(site, server).is_none();
    let uploads = Uploads {
        // Also when the app has a file of its own: the server sees by itself when that is gone.
        arrive: settings.uploads.arrive && site.runtime == Runtime::Php,
        open: settings.uploads.open,
        paths: known
            .values(AllowedWhat::Path, Check::Uploads)
            .map(str::to_owned)
            .collect(),
    };
    Protection {
        mode: site.protection_mode.engine(),
        pages,
        health_path: (site.health_path != "/up").then(|| site.health_path.clone()),
        sign_in: (limits && settings.sign_in.on).then(|| SignInLimit {
            path: settings.sign_in.path.clone(),
            per_minute: settings.sign_in.per_minute,
            only_watches: settings.sign_in.only_watches,
            allowed: known.networks(Check::SignIn),
        }),
        site: (limits && settings.site.on).then(|| SiteLimit {
            per_minute: settings.site.per_minute,
            allowed: known.networks(Check::Site),
            paths: known
                .values(AllowedWhat::Path, Check::Site)
                .map(str::to_owned)
                .collect(),
        }),
        uploads: (settings.uploads.on && (uploads.arrive || uploads.open)).then_some(uploads),
    }
}

/// Whether the server should count less than before. It then goes before a change of how visitors arrive,
/// so that no limit counts a proxy as one visitor in between.
fn fewer_limits(before: &Protection, after: &Protection) -> bool {
    (before.sign_in.is_some() && after.sign_in.is_none()) || (before.site.is_some() && after.site.is_none())
}

/// One worker at a time looks what the server of a site has, sends, and notes the answer. Otherwise an On that
/// is still on its way could land after an Off. Every [`send`] renews it.
pub fn turn(site: &Site) -> laravel::Result<cache::Lock> {
    cache::lock(&format!("site:protection:{}", site.id), 15.minutes())
}

/// Whether a setup says something about it. The server hears nothing of a site that nobody ever protected, and
/// nothing old after a restore.
pub fn in_setup(connection: &Connection, server: &Server, site: &Site) -> bool {
    site.protection_since.is_some() && !site.protection_held && connection.agent() && supported(server)
}

/// What a setup of a site sends besides the site itself.
pub struct ForSetup<'a> {
    turn: &'a cache::Lock,
    wanted: Protection,
    first: Option<Protection>,
}

impl<'a> ForSetup<'a> {
    /// Only with the turn, because another worker could have sent something since `site` was read.
    pub async fn of(turn: &'a cache::Lock, server: &Server, site: &mut Site) -> laravel::Result<Self> {
        let now = Site::find_or_fail(site.id).await?;
        site.protection_sent = now.protection_sent;
        site.protection_unsure = now.protection_unsure;
        site.protection_freed = now.protection_freed;
        site.protection_refuses = now.protection_refuses;
        let wanted = wanted(site, server, &Known::load(site.id).await?);
        let sent = site.protection_sent.as_ref();
        // When nobody knows what the server has, it can be both limits. And no limit goes there or gets
        // stricter before how visitors arrive: those that stay are the ones that the server has. What only
        // watched there would refuse with On, so it waits too.
        let unsure = site.protection_unsure && (wanted.sign_in.is_none() || wanted.site.is_none());
        let first = if unsure {
            Some(without_limits(&wanted))
        } else {
            sent.filter(|sent| fewer_limits(sent, &wanted)).map(|sent| {
                let same = wanted.mode != Mode::On || sent.mode == Mode::On;
                Protection {
                    sign_in: sent.sign_in.clone().filter(|_| same && wanted.sign_in.is_some()),
                    site: sent.site.clone().filter(|_| same && wanted.site.is_some()),
                    ..wanted.clone()
                }
            })
        };
        Ok(Self { turn, wanted, first })
    }

    pub async fn before(&self, connection: &Connection, site: &mut Site) -> laravel::Result<()> {
        if let Some(first) = &self.first {
            send(self.turn, connection, site, first).await?;
        }
        Ok(())
    }

    /// The server refuses every change of a site whose settings it lost. It gets them again, and then takes
    /// the site. Without the limits until it has how visitors arrive.
    pub async fn put_back(&self, connection: &Connection, site: &mut Site, refused: &str) -> laravel::Result<bool> {
        if !refused.contains(protection::SETTINGS_LOST) {
            return Ok(false);
        }
        send(self.turn, connection, site, &without_limits(&self.wanted)).await?;
        Ok(true)
    }

    pub async fn after(&self, connection: &Connection, site: &mut Site) -> laravel::Result<()> {
        if self.first.is_none() || !in_step(site, &self.wanted) {
            send(self.turn, connection, site, &self.wanted).await?;
        }
        Ok(())
    }
}

fn without_limits(wanted: &Protection) -> Protection {
    Protection {
        sign_in: None,
        site: None,
        ..wanted.clone()
    }
}

/// Gives it to the server, and remembers that the server took it. Until it has answered, nobody knows
/// whether it did.
pub async fn send(
    turn: &cache::Lock,
    connection: &Connection,
    site: &mut Site,
    wanted: &Protection,
) -> laravel::Result<()> {
    // Until the server has all of it, what a deploy took out is still missing there.
    let freed = site.protection_freed.as_ref().map(|freed| freed.0.clone());
    send_with(turn, connection, site, wanted, [freed, None]).await
}

/// `freed`: the kinds of pages that are missing only for a coming release, until the server has answered and
/// after that.
async fn send_with(
    turn: &cache::Lock,
    connection: &Connection,
    site: &mut Site,
    wanted: &Protection,
    freed: [Option<Vec<Check>>; 2],
) -> laravel::Result<()> {
    let command = protection::apply(site.id, wanted)?;
    if !turn.refresh().await? {
        return Err(laravel::Error::msg(
            "The protection of this site took too long, so nothing more was sent. Try the setup again.",
        ));
    }
    let [until_then, after] = freed.map(|kinds| kinds.map(Json));
    update!(site {
        protection_unsure: true,
        protection_freed: until_then,
    })
    .await?;
    commands::require(connection, &command).await?;
    let had = site.protection_sent.as_ref().map(|sent| &*sent.0);
    let refuses = &site.protection_refuses;
    let refuses = refuses.after(had, wanted, site.protection_since, laravel::now().timestamp());
    update!(site {
        protection_sent: Some(Json(Box::new(wanted.clone()))),
        protection_unsure: false,
        protection_freed: after,
        protection_refuses: Json(refuses),
    })
    .await?;
    Ok(())
}

/// Before another release goes live: the server stops refusing the pages that this one can have itself. Its
/// next visit brings back what the live release allows, also when this one never got there: all that the site
/// should have, or after a setup that failed only what [`refuse_again`] says. A deploy and a
/// rollback go on when this does not work: the protection must not keep a site from its way out of an outage.
pub async fn let_through(connection: &Connection, server: &Server, site: &Site, coming: &Release) {
    if !in_setup(connection, server, site) {
        return;
    }
    let work = async {
        let turn = &turn(site)?;
        let work = turn.block(1.minutes()).get(async || {
            let mut now = Site::find_or_fail(site.id).await?;
            if now.protection_unsure && now.setup_status == SetupStatus::Failed {
                // Nobody knows what the server has, and what the site should have did not work.
                return Ok(());
            }
            let mut rules = if now.protection_unsure {
                without_limits(&wanted(&now, server, &Known::load(now.id).await?))
            } else {
                now.protection_sent
                    .as_ref()
                    .map(|sent| *sent.0.clone())
                    .unwrap_or_default()
            };
            let has = pages_of(&now, coming.id).await?;
            let mut freed = now
                .protection_freed
                .as_ref()
                .map_or_else(Vec::new, |freed| freed.0.clone());
            rules.pages.retain(|kind| {
                let stays = *kind == Check::SecretFiles || has.as_ref().is_some_and(|has| !has.contains(kind));
                if !stays {
                    freed.push(*kind);
                }
                stays
            });
            if (rules.mode == Mode::On || now.protection_unsure) && !in_step(&now, &rules) {
                let freed = [Some(freed.clone()), Some(freed)];
                Box::pin(send_with(turn, connection, &mut now, &rules, freed)).await?;
            }
            Ok(())
        });
        Box::pin(work).await
    };
    if let Err(error) = Box::pin(work).await {
        tracing::warn!(site_id = site.id, %error, "could not let the pages of a coming release through");
    }
}

/// After [`let_through`], for a site whose setup failed: nothing new goes there, but the server refuses again
/// what the live release does not have itself. That is what it refused before when the coming one never got there.
pub async fn refuse_again(turn: &cache::Lock, connection: &Connection, site: &mut Site) -> laravel::Result<()> {
    let (Some(freed), Some(live), Some(sent)) =
        (&site.protection_freed, site.current_release_id, &site.protection_sent)
    else {
        return Ok(());
    };
    let Some(has) = pages_of(site, live).await? else {
        return Ok(());
    };
    let (stay, back): (Vec<Check>, Vec<Check>) = freed.0.iter().partition(|kind| has.contains(kind));
    let mut rules = *sent.0.clone();
    // When the answer got lost, the freed ones are still in what the server took last.
    let refused = |kind: &Check| back.contains(kind) || (rules.pages.contains(kind) && !freed.0.contains(kind));
    rules.pages = Check::PAGES.into_iter().filter(refused).collect();
    if in_step(site, &rules) {
        return Ok(());
    }
    // Remembered until the server has them back, so the next visit tries again.
    let freed = [Some(freed.0.clone()), Some(stay).filter(|stay| !stay.is_empty())];
    Box::pin(send_with(turn, connection, site, &rules, freed)).await
}

/// The kinds of pages that a release has itself. `None` when nobody has read it.
async fn pages_of(site: &Site, release_id: u64) -> laravel::Result<Option<Vec<Check>>> {
    if let Some(code) = site
        .protection_code
        .as_ref()
        .filter(|code| code.release_id == release_id)
    {
        return Ok(code.pages.clone());
    }
    let reading = SiteAppReading::first_where(SiteAppReading::release_id.eq(release_id)).await?;
    Ok(reading.and_then(|reading| reading.facts.0.pages))
}

/// Whether the server has it already. One that never heard of it has nothing to turn off.
pub fn in_step(site: &Site, wanted: &Protection) -> bool {
    let sent = site.protection_sent.as_ref();
    !site.protection_unsure && sent.map_or(!wanted.is_active(), |sent| *sent.0 == *wanted)
}

/// Whether only a newer agent can work on the site. Off counts too, until the server has it.
pub fn needs_agent(site: &Site) -> bool {
    let has = site.protection_sent.as_ref();
    site.protection_mode != ProtectionMode::Off
        || site.protection_unsure
        || has.is_some_and(|sent| *sent.0 != Protection::default())
}

/// Somebody chose Off, and nobody knows yet that the server took it.
pub fn off_waits(site: &Site) -> bool {
    site.protection_mode == ProtectionMode::Off && !in_step(site, &Protection::default())
}

/// Whether nobody has said yet whose sign-in tries an address made.
pub fn asks(site: &Site) -> bool {
    let sign_in = &site.protection.sign_in;
    match site.protection_mode {
        ProtectionMode::Off => false,
        ProtectionMode::Watch => !sign_in.answered,
        ProtectionMode::On => sign_in.only_watches,
    }
}

/// Checks what stands for itself, and changes the settings.
fn change(settings: &mut ProtectionSettings, wish: &Wish) -> Result<(), InvalidInput> {
    let mut errors = InvalidInput::default();
    settings.scanners = wish.scanners.unwrap_or(settings.scanners);
    settings.limits = wish.limits.unwrap_or(settings.limits);
    if let Some(wish) = &wish.sign_in {
        settings.sign_in.on = wish.on.unwrap_or(settings.sign_in.on);
        if let Some(path) = wish.path.as_deref().map(str::trim) {
            if !protection::is_sign_in_path(path) {
                errors.add("sign_in.path", "Write a path such as /login.");
            }
            path.clone_into(&mut settings.sign_in.path);
        }
        if let Some(limit) = wish.per_minute {
            if !SIGN_IN_STEPS.contains(&limit) {
                errors.add("sign_in.per_minute", choose(&SIGN_IN_STEPS));
            }
            settings.sign_in.per_minute = limit;
        }
    }
    if let Some(wish) = &wish.site {
        settings.site.on = wish.on.unwrap_or(settings.site.on);
        if let Some(limit) = wish.per_minute {
            if !SITE_STEPS.contains(&limit) {
                errors.add("site.per_minute", choose(&SITE_STEPS));
            }
            settings.site.per_minute = limit;
        }
    }
    if let Some(wish) = &wish.uploads {
        settings.uploads.on = wish.on.unwrap_or(settings.uploads.on);
        settings.uploads.arrive = wish.arrive.unwrap_or(settings.uploads.arrive);
        settings.uploads.open = wish.open.unwrap_or(settings.uploads.open);
    }
    if errors.is_empty() { Ok(()) } else { Err(errors) }
}

/// `Choose 3, 5 or 10.`
fn choose(steps: &[u32]) -> String {
    let mut words: Vec<String> = steps.iter().map(|step| thousands(u64::from(*step))).collect();
    let last = words.pop().unwrap_or_default();
    format!("Choose {} or {last}.", words.join(", "))
}

/// A number as people read it: `1,265`.
pub fn thousands(number: u64) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// What changed, for the Diary.
fn changes(before: &ProtectionSettings, after: &ProtectionSettings) -> Vec<String> {
    let switch = |on: bool| if on { "on" } else { "off" };
    let mut list = Vec::new();
    if before.scanners != after.scanners {
        list.push(format!("scanner pages {}", switch(after.scanners)));
    }
    if before.limits != after.limits {
        list.push(format!("both limits {}", switch(after.limits)));
    }
    let (sign_in, was) = (&after.sign_in, &before.sign_in);
    if sign_in.on != was.on {
        list.push(format!("sign-in limit {}", switch(sign_in.on)));
    }
    if sign_in.per_minute != was.per_minute {
        list.push(format!("sign-in limit {} a minute", sign_in.per_minute));
    }
    if sign_in.path != was.path {
        list.push(format!("sign-in at {}", sign_in.path));
    }
    if after.site.on != before.site.on {
        list.push(format!("limit of the whole site {}", switch(after.site.on)));
    }
    if after.site.per_minute != before.site.per_minute {
        let limit = thousands(u64::from(after.site.per_minute));
        list.push(format!("limit of the whole site {limit} a minute"));
    }
    let (uploads, was) = (&after.uploads, &before.uploads);
    if uploads.on != was.on {
        list.push(format!("checks of files {}", switch(uploads.on)));
    }
    if uploads.arrive != was.arrive {
        list.push(format!("check of files that arrive {}", switch(uploads.arrive)));
    }
    if uploads.open != was.open {
        list.push(format!("open files without scripts {}", switch(uploads.open)));
    }
    list
}

/// Saves what somebody chose, and sends it to the server when that has to know it.
pub async fn save(user: &User, site: &Site, remote: &dyn Remote, wish: &Wish) -> laravel::Result<(Site, Saved)> {
    let question = Box::pin(open_question(site, remote, wish)).await?;
    // Boxed: with the request around it, the future would be too large for the stack of a worker.
    boxed_transaction(async || Box::pin(saved(user, site, wish, question)).await).await
}

async fn saved(user: &User, site: &Site, wish: &Wish, question: bool) -> laravel::Result<(Site, Saved)> {
    let off = wish.mode == Some(ProtectionMode::Off);
    let (server, mut site) = Box::pin(locked(site, off)).await?;
    let mut settings = site.protection.0.clone();
    change(&mut settings, wish)?;
    if wish.limits == Some(true)
        && !site.protection.limits
        && let Some((need, behind)) = need(&site, &server)
    {
        invalid!(limits => needs(need, behind));
    }
    if settings.uploads.arrive
        && !site.protection.uploads.arrive
        && let Some(need) = files_need(&site).filter(|need| *need != FilesNeed::File)
    {
        let mut errors = InvalidInput::default();
        errors.add("uploads.arrive", need.text());
        return Err(errors.into());
    }
    let from = site.protection_mode;
    // Watch again means seven more days. Every other choice that is there already changes nothing.
    let mode = wish.mode.filter(|mode| *mode != from || *mode == ProtectionMode::Watch);
    let changed = changes(&site.protection, &settings);
    let alert = site.protection_alert.as_ref().map(|alert| alert.check);
    let mut needs = site.protection_needs;
    let now = laravel::now().timestamp();
    // The question belongs to Watch, and the alert to one check.
    if let Some(check) = wish.keep.map(ProtectionCheck::engine) {
        needs = match needs {
            Some(ProtectionNeed::Alert) if alert == Some(check) => None,
            Some(ProtectionNeed::Look) => Some(ProtectionNeed::Ready),
            other => other,
        };
        if check == Check::SignIn {
            // The answer starts a limit that waited for it, so there has to be one.
            if settings.sign_in.only_watches {
                if let Some((need, behind)) = need(&site, &server) {
                    invalid!(keep => self::needs(need, behind));
                }
                if !settings.limits || !settings.sign_in.on {
                    invalid!(keep => "Turn the sign-in limit on first.");
                }
            }
            settings.sign_in.answer();
        }
    }
    if needs == Some(ProtectionNeed::Alert) && alert.is_some_and(|check| touched(wish, check)) {
        needs = None;
    }
    let (mut since, mut ends_at) = (site.protection_since, site.protection_watch_ends_at);
    let mut kept_alert = site.protection_alert.clone();
    if let Some(mode) = mode {
        since = Some(now);
        needs = None;
        kept_alert = None;
        match mode {
            ProtectionMode::Off => ends_at = None,
            ProtectionMode::Watch => {
                ends_at = Some(now.plus(WATCH_DAYS.days()));
                settings.sign_in.answered = false;
                settings.sign_in.only_watches = false;
            }
            // From Watch it keeps its end: that says since when there are numbers.
            ProtectionMode::On => settings.sign_in.only_watches = question && !settings.sign_in.answered,
        }
    }
    let mut next = site.clone();
    next.protection_mode = mode.unwrap_or(from);
    next.protection = Json(settings.clone());
    next.protection_since = since;
    let reaches = reaches(&next, &server).await?;
    let same = mode.is_none() && settings == site.protection.0 && needs == site.protection_needs;
    if same && !reaches {
        return Ok((site, Saved::Same));
    }
    refuse_busy(&server, &site, reaches).await?;
    update!(site {
        protection_mode: next.protection_mode,
        protection: Json(settings),
        protection_since: since,
        protection_watch_ends_at: ends_at,
        protection_needs: needs,
        protection_alert: kept_alert,
    })
    .await?;
    if !same {
        let mut meta = json!({ "changed": changed });
        if let Some(mode) = mode {
            meta["from"] = json!(from);
            meta["to"] = json!(mode);
        }
        if let Some(check) = wish.keep {
            meta["keep"] = json!(check);
        }
        let words = &site.domain;
        AuditLog::for_team(user, site.team_id, "site.protection", words, "succeeded", Some(meta)).await?;
    }
    read_code(&site).await?;
    Box::pin(finish(site, reaches)).await
}

/// Whether this wish is about the check that an alert names.
fn touched(wish: &Wish, check: Check) -> bool {
    match check {
        Check::SignIn => wish.limits.is_some() || wish.sign_in.is_some(),
        Check::Site => wish.limits.is_some() || wish.site.is_some(),
        Check::Uploads => wish.uploads.is_some(),
        _ => false,
    }
}

/// Whether Watch found an address that only the owner can judge. It decides if the sign-in limit refuses
/// from the start, so it is asked before the change and not in it.
async fn open_question(site: &Site, remote: &dyn Remote, wish: &Wish) -> laravel::Result<bool> {
    let turns_on = wish.mode == Some(ProtectionMode::On) && site.protection_mode == ProtectionMode::Watch;
    if !turns_on || site.protection.sign_in.answered {
        return Ok(false);
    }
    let server = Server::find_or_fail(site.server_id).await?;
    if !supported(&server) || need(site, &server).is_some() {
        return Ok(false);
    }
    let Some(seen) = protection_seen::ask(remote, &server, site.id).await else {
        invalid!(mode => "The server did not answer, so nothing was changed. Try again in a minute.");
    };
    let since = site.protection_since.unwrap_or(site.created_at);
    Ok(protection_seen::question(&seen.rows, since, &TimeZone::UTC).is_some())
}

/// Lets somebody or something through a check.
pub async fn allow(user: &User, site: &Site, new: &NewAllowance) -> laravel::Result<(Site, Saved)> {
    let (check, values) = Box::pin(checked(new)).await?;
    boxed_transaction(async || Box::pin(allowed(user, site, new.what, check, &values)).await).await
}

async fn allowed(
    user: &User,
    site: &Site,
    what: AllowedWhat,
    check: ProtectionCheck,
    values: &[String],
) -> laravel::Result<(Site, Saved)> {
    let (server, mut site) = Box::pin(locked(site, false)).await?;
    let before = Known::load(site.id).await?;
    let added: Vec<&String> = values
        .iter()
        .filter(|value| !before.values(what, check.engine()).any(|known| known == *value))
        .collect();
    // It answers whose tries they were, and that starts the limit. One that is off goes on asking.
    let settings = &site.protection;
    let answers =
        check == ProtectionCheck::SignIn && settings.limits && settings.sign_in.on && need(&site, &server).is_none();
    if added.is_empty() {
        if answers && asks(&site) {
            let wish = Wish {
                keep: Some(check),
                ..Wish::default()
            };
            return Box::pin(saved(user, &site, &wish, false)).await;
        }
        return Ok((site, Saved::Same));
    }
    if before.allowed.len() + added.len() > MAX_ALLOWED {
        invalid!(allowed => format!("At most {MAX_ALLOWED} can be allowed. Undo one first."));
    }
    for value in &added {
        create!(SiteProtectionAllowance {
            site_id: site.id,
            what,
            value: value.as_str(),
            check_name: check,
            by_name: &user.name,
        })
        .await?;
    }
    let mut settings = site.protection.0.clone();
    if answers {
        settings.sign_in.answer();
    }
    let alert = site.protection_alert.as_ref().map(|alert| alert.check);
    let needs = match site.protection_needs {
        Some(ProtectionNeed::Alert) if alert == Some(check.engine()) => None,
        Some(ProtectionNeed::Look) if answers => Some(ProtectionNeed::Ready),
        other => other,
    };
    let mut next = site.clone();
    next.protection = Json(settings.clone());
    let reaches = reaches(&next, &server).await?;
    refuse_busy(&server, &site, reaches).await?;
    update!(site {
        protection: Json(settings),
        protection_needs: needs,
    })
    .await?;
    let meta = json!({ "what": what, "values": added, "check": check });
    let words = &site.domain;
    AuditLog::for_team(
        user,
        site.team_id,
        "site.protection.allow",
        words,
        "succeeded",
        Some(meta),
    )
    .await?;
    Box::pin(finish(site, reaches)).await
}

/// Takes back what somebody allowed.
pub async fn undo(user: &User, site: &Site, id: Uuid) -> laravel::Result<(Site, Saved)> {
    boxed_transaction(async || Box::pin(undone(user, site, id)).await).await
}

async fn undone(user: &User, site: &Site, id: Uuid) -> laravel::Result<(Site, Saved)> {
    let (server, site) = Box::pin(locked(site, false)).await?;
    let allowance = SiteProtectionAllowance::query()
        .filter(SiteProtectionAllowance::site_id.eq(site.id) & SiteProtectionAllowance::public_id.eq(id))
        .first()
        .await?
        .or_abort(404)?;
    let meta = json!({ "what": allowance.what, "values": [&allowance.value], "check": allowance.check_name });
    allowance.delete().await?;
    let reaches = reaches(&site, &server).await?;
    refuse_busy(&server, &site, reaches).await?;
    let words = &site.domain;
    AuditLog::for_team(
        user,
        site.team_id,
        "site.protection.undo",
        words,
        "succeeded",
        Some(meta),
    )
    .await?;
    Box::pin(finish(site, reaches)).await
}

/// The site under its locks, when its protection can be changed at all. Off can always be chosen: a site
/// must not stay with a mode that its server cannot do.
async fn locked(site: &Site, off: bool) -> laravel::Result<(Server, Site)> {
    let (server, site) = site_domains::lock(site).await?;
    if site.removing() {
        invalid!(mode => "This site is being removed.");
    }
    if let Some(reason) = agent_refusal(&server, PROTECTION_AGENT).filter(|_| !off) {
        invalid!(mode => reason);
    }
    Ok((server, site))
}

/// While a setup runs, nothing can be changed, also when the server seems to have it already: that setup has
/// read what was chosen before, and sends it.
async fn refuse_busy(server: &Server, site: &Site, reaches: bool) -> laravel::Result<()> {
    if !reaches && site.setup_status != SetupStatus::Running {
        return Ok(());
    }
    if let Some(reason) = site_domains::busy_with(server, site).await? {
        invalid!(mode => reason);
    }
    Ok(())
}

/// Whether the server has to hear of it. After a failed setup, the same choice is one more try.
async fn reaches(site: &Site, server: &Server) -> laravel::Result<bool> {
    if site.protection_since.is_none() {
        return Ok(false);
    }
    let wanted = wanted(site, server, &Known::load(site.id).await?);
    Ok(site.protection_held || !in_step(site, &wanted) || site.setup_status == SetupStatus::Failed)
}

async fn finish(mut site: Site, reaches: bool) -> laravel::Result<(Site, Saved)> {
    if !reaches {
        return Ok((site, Saved::Kept));
    }
    let started = site.setup_status != SetupStatus::Pending;
    if site.protection_held {
        // Nobody knows what the server has, so it gets everything, also Off.
        update!(site {
            protection_held: false,
            protection_unsure: true,
        })
        .await?;
    }
    site_domains::apply_soon(&mut site).await?;
    Ok((site, if started { Saved::Started } else { Saved::Later }))
}

/// Reads the live release, unless that was done. The protection asks which pages the app has itself, and the next visit
/// of the server brings the answer there. A PHP app can have Horizon, and Settings offers it before there is a Redis.
pub async fn read_code(site: &Site) -> laravel::Result<()> {
    if site.current_release_id.is_none() || live_code(site).is_some() {
        return Ok(());
    }
    let protected = site.protection_mode != ProtectionMode::Off;
    if protected || site.runtime == Runtime::Php {
        let site = site.clone();
        ReadLiveCode { site }.dispatch().await?;
    }
    Ok(())
}

pub fn needs(need: Need, behind: Option<Behind>) -> &'static str {
    match (need, behind) {
        (Need::Nginx, _) => "Limits need Nginx. This server has Caddy, which has none built in.",
        (Need::RealAddress, Some(Behind::Cloudflare)) => {
            "Visitors come through Cloudflare, and Sokmo sees only its addresses. A limit would refuse everybody. \
             Set how visitors arrive first."
        }
        (Need::RealAddress, _) => {
            "Visitors come through a proxy, and Sokmo sees only its address. A limit would refuse everybody. Set how \
             visitors arrive first."
        }
    }
}

/// Which check lets what through, in the form that goes to the server. Nothing of the request goes there.
async fn checked(new: &NewAllowance) -> laravel::Result<(ProtectionCheck, Vec<String>)> {
    use ProtectionCheck as Check;

    if new.check == Some(Check::SecretFiles) {
        invalid!(check => "Nobody may read secret files, so they cannot be allowed.");
    }
    match new.what {
        AllowedWhat::Address => {
            let Some(check) = new.check.filter(|check| matches!(check, Check::SignIn | Check::Site)) else {
                invalid!(check => "Choose the sign-in limit or the limit of the whole site.");
            };
            if new.addresses.is_empty() || new.addresses.len() > MOST_ADDRESSES {
                invalid!(addresses => format!("Write 1 to {MOST_ADDRESSES} addresses."));
            }
            let cloudflare = CloudflareList::current().await?.list();
            let mut errors = InvalidInput::default();
            let mut values = Vec::new();
            for (index, text) in new.addresses.iter().enumerate() {
                let field = format!("addresses.{index}");
                match address(text) {
                    None => {
                        errors.add(field, "This is not an address.");
                    }
                    Some(ip) if cloudflare.contains(ip) => {
                        errors.add(field, "This is an address of Cloudflare. It would allow everybody.");
                    }
                    Some(ip) => values.extend(protection::visitor(ip).map(|network| network.short())),
                }
            }
            if !errors.is_empty() {
                return Err(errors.into());
            }
            values.sort_unstable();
            values.dedup();
            Ok((check, values))
        }
        AllowedWhat::Path => {
            let path = new.path.as_deref().unwrap_or_default().trim();
            if !protection::is_allowed_path(path) {
                invalid!(path => "Write a page such as /invoices, or /invoices/* with everything below it.");
            }
            // Without a check it is about the limit of the whole site.
            let check = new
                .check
                .filter(|check| *check == Check::Uploads)
                .unwrap_or(Check::Site);
            Ok((check, vec![path.to_owned()]))
        }
        AllowedWhat::Pages => {
            let Some(check) = new
                .check
                .filter(|check| matches!(check, Check::Wordpress | Check::DatabaseTools))
            else {
                invalid!(check => "Choose WordPress pages or database tools.");
            };
            Ok((check, vec![check.engine().as_str().to_owned()]))
        }
    }
}

/// One address, or the /64 that Sokmo shows for one visitor over IPv6.
fn address(text: &str) -> Option<std::net::IpAddr> {
    let text = text.trim();
    let one = text
        .strip_suffix("/64")
        .filter(|text| text.contains(':'))
        .unwrap_or(text);
    let address: std::net::IpAddr = one.parse().ok()?;
    let known = Network::parse(text).is_ok();
    (known && !address.is_unspecified() && !address.is_multicast()).then_some(address)
}

/// What the site's pages and lists show of its mode. `None` when its server cannot protect it, and never
/// heard that it should.
pub fn shown_mode(site: &Site, server: &Server) -> Option<ProtectionMode> {
    let begun = site.protection_mode != ProtectionMode::Off || site.protection_sent.is_some() || site.protection_unsure;
    (begun || supported(server)).then_some(site.protection_mode)
}

/// What the server lacks to protect its sites.
pub fn lacks(server: &Server) -> Option<String> {
    agent_refusal(server, PROTECTION_AGENT).filter(|_| !supported(server))
}

/// Whether some of what this hour has may only have been counted: Watch came before, also with Off in between,
/// and the server took On in this hour or later. A sign-in limit that still waits for its answer says so itself.
pub fn only_counted(site: &Site, at: u64, hour: &Hour) -> bool {
    let before = |time: Timestamp| i64::try_from(at).is_ok_and(|at| at < time.as_second());
    let refuses = &site.protection_refuses;
    let watches = |check: Check| {
        site.protection_sent.as_ref().is_some_and(|sent| {
            let alone = sent.sign_in.as_ref().is_some_and(|limit| limit.only_watches);
            sent.mode == Mode::Watch || (check == Check::SignIn && alone)
        })
    };
    let watched = |check: Check| {
        watches(check) || site.protection_watch_ends_at.is_some() || refuses.counted_until(check).is_some_and(before)
    };
    let waits = |check: Check| check == Check::SignIn && site.protection.sign_in.only_watches;
    let early = |check: Check| refuses.of(check).is_none_or(before);
    let mut counts = hour.refused.iter().filter(|(_, count)| **count > 0);
    site.protection_mode == ProtectionMode::On
        && counts.any(|(check, _)| !waits(*check) && watched(*check) && early(*check))
}

/// Since when there are numbers of this site: Watch counts too.
pub fn counted_from(site: &Site) -> Timestamp {
    let since = site.protection_since.unwrap_or(site.created_at);
    let watched = site
        .protection_watch_ends_at
        .map(|ends_at| ends_at.minus(WATCH_DAYS.days()));
    watched.map_or(since, |watched| watched.min(since))
}
