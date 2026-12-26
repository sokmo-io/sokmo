//! The protection of a site, for agents. They get numbers, and never the address of a visitor.

use std::collections::BTreeMap;

use laravel::time::{Dates, ToSpan};
use sokmo_engine::protection::Files;
use sokmo_mcp::{ProtectionFiles, ProtectionLimit, ProtectionMode as Mode};

use super::{Result, internal, refused};
use crate::actions::protection_sums;
use crate::actions::site_protection::{self, SignInWish, SiteWish, UploadsWish, Wish, thousands};
use crate::models::{ProtectionMode, Site, SiteProtectionDay, User};
use crate::services::remote::Remote;

const NEWER: &str = "This needs sokmo-agent 0.16.0 or newer on the site's server.";

fn limit(on: bool, per_minute: u32) -> ProtectionLimit {
    let seconds = 60.0 / f64::from(per_minute.max(1));
    let every = match per_minute {
        60 => "one every second".to_owned(),
        61.. => format!("{} every second", thousands(u64::from(per_minute / 60))),
        _ => format!("one every {} seconds", (seconds * 10.0).round() / 10.0),
    };
    ProtectionLimit {
        on,
        per_minute,
        means: format!("{} at once, then {every}", thousands(u64::from(per_minute))),
    }
}

pub(super) async fn of(site: &Site) -> Result<sokmo_mcp::Protection> {
    if site_protection::shown_mode(site, &site.server).is_none() {
        return Err(sokmo_mcp::PanelError::Conflict(NEWER.into()));
    }
    read(site).await
}

async fn read(site: &Site) -> Result<sokmo_mcp::Protection> {
    let settings = &site.protection.0;
    let need = site_protection::need(site, &site.server);
    let names = site_protection::live_pages(site).unwrap_or_default().iter();
    let LastDay {
        refused,
        only_counted,
        files,
    } = last_day(site).await.map_err(internal)?;
    Ok(sokmo_mcp::Protection {
        mode: match site.protection_mode {
            ProtectionMode::Off => Mode::Off,
            ProtectionMode::Watch => Mode::Watch,
            ProtectionMode::On => Mode::On,
        },
        off_waits: site_protection::off_waits(site),
        held: site.protection_held,
        since: site.protection_since.map(|at| at.to_string()),
        watch_ends_at: site
            .protection_watch_ends_at
            .filter(|_| site.protection_mode == ProtectionMode::Watch)
            .map(|at| at.to_string()),
        scanners: settings.scanners,
        pages_of_the_app: names.map(|check| check.as_str().to_owned()).collect(),
        limits: settings.limits,
        limits_need: need.map(|(need, behind)| site_protection::needs(need, behind).to_owned()),
        sign_in_path: settings.sign_in.path.clone(),
        sign_in: limit(settings.sign_in.on, settings.sign_in.per_minute),
        sign_in_only_watches: settings.sign_in.only_watches,
        site: limit(settings.site.on, settings.site.per_minute),
        uploads: ProtectionFiles {
            on: settings.uploads.on,
            arrive: settings.uploads.arrive,
            arrive_needs: site_protection::files_need(site).map(|need| need.text().to_owned()),
            open_without_scripts: settings.uploads.open,
            reached_in_24_hours: files.reached,
            with_scripts_in_24_hours: files.scripts,
            not_checked_in_24_hours: files.unchecked,
            at_least: files.at_least,
        },
        refused_in_24_hours: refused,
        some_only_counted: only_counted,
        needs_agent: site_protection::lacks(&site.server),
        needs_a_look: site.protection_needs.is_some(),
    })
}

#[derive(Default)]
struct LastDay {
    refused: BTreeMap<String, u64>,
    /// Some of them may be from before the server refused anything.
    only_counted: bool,
    /// The files that reached the app.
    files: Files,
}

async fn last_day(site: &Site) -> laravel::Result<LastDay> {
    let from = u64::try_from(laravel::now().minus(1.day()).timestamp().as_second())?;
    let days = SiteProtectionDay::query()
        .filter(SiteProtectionDay::site_id.eq(site.id))
        .filter(SiteProtectionDay::day.ge(protection_sums::first_day(1)?))
        .get()
        .await?;
    let mut last = LastDay::default();
    for (at, hour) in days.iter().flat_map(|day| day.hours.range(from..)) {
        last.only_counted |= site_protection::only_counted(site, *at, hour);
        for (check, count) in &hour.refused {
            *last.refused.entry(check.as_str().to_owned()).or_default() += count;
        }
        if let Some(files) = hour.files {
            last.files.reached += files.reached;
            last.files.scripts += files.scripts;
            last.files.unchecked += files.unchecked;
            last.files.at_least |= files.at_least;
        }
    }
    Ok(last)
}

pub(super) async fn set(user: &User, site: &Site, input: sokmo_mcp::SetProtection) -> Result<sokmo_mcp::Protection> {
    let sign_in = SignInWish {
        on: None,
        path: input.sign_in_path,
        per_minute: input.sign_ins_per_minute,
    };
    let uploads = UploadsWish {
        on: input.check_files,
        arrive: input.check_files_that_arrive,
        open: input.open_files_without_scripts,
    };
    let any = uploads.on.or(uploads.arrive).or(uploads.open).is_some();
    let wish = Wish {
        mode: input.mode.map(|mode| match mode {
            Mode::Off => ProtectionMode::Off,
            Mode::Watch => ProtectionMode::Watch,
            Mode::On => ProtectionMode::On,
        }),
        scanners: input.scanners,
        limits: input.limits,
        sign_in: (sign_in.path.is_some() || sign_in.per_minute.is_some()).then_some(sign_in),
        site: input.requests_per_minute.map(|limit| SiteWish {
            on: None,
            per_minute: Some(limit),
        }),
        uploads: any.then_some(uploads),
        keep: None,
    };
    let remote = laravel::resolve::<dyn Remote>().await.map_err(internal)?;
    Box::pin(site_protection::save(user, site, &*remote, &wish))
        .await
        .map_err(refused)?;
    let mut now = Site::find_or_fail(site.id).await.map_err(internal)?;
    now.load(Site::server).await.map_err(internal)?;
    // Also when Off was the end of it on a server that never heard of it.
    read(&now).await
}
