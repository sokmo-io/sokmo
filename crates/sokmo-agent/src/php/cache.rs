//! What the PHP of a site keeps between requests, and whether it can go on with that after a deploy.
//!
//! PHP itself says it: a small script, [`LOOK`], runs in the site's own PHP-FPM. The site can change what it says and
//! so harm only itself. An answer that cannot be read counts as "not sure", and then PHP reloads. See
//! `docs/decisions/0026-php-sites.md`.

use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::Deserialize;
use sokmo_engine::SiteTarget;

use crate::host::Host;

const FOLDER: &str = "/usr/lib/sokmo-php-cache";
/// Every site's PHP can read it. A new text counts as a changed file, so PHP reloads once and then has it.
pub const LOOK_PATH: &str = "/usr/lib/sokmo-php-cache/look.php";
const LOOK: &str = include_str!("cache/look.php");
pub const COMPILE_PATH: &str = "/usr/lib/sokmo-php-cache/compile.php";
const COMPILE: &str = include_str!("cache/compile.php");

/// It took 5 to 70 ms for up to 15,700 files.
const LIMIT: Duration = Duration::from_secs(3);

/// What all sites together may keep of older releases, as a part of the server's memory.
const SHARE: u64 = 10;

/// What PHP holds of one release.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Kept {
    bytes: u64,
    files: u64,
}

impl Kept {
    /// PHP needs more than it says for each file: 13.2 MB for files that add up to 10.8.
    fn memory(self) -> u64 {
        self.bytes.saturating_add(self.bytes / 4)
    }

    /// PHP knows most files by two names. Measured: 887 names for 452 files.
    fn names(self) -> u64 {
        self.files.saturating_mul(2)
    }
}

/// What PHP keeps now.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cache {
    /// Nothing new fits any more, or PHP is about to empty it.
    full: bool,
    used: u64,
    free: u64,
    wasted: u64,
    names: u64,
    most_names: u64,
    pub releases: BTreeMap<String, Kept>,
    /// Files that the app loads through `current`. PHP does not look again where that leads.
    through_current: u64,
    /// Files outside of the releases that changed since PHP started.
    changed: u64,
    /// The same for the files with the settings of PHP.
    settings: u64,
    preloads: bool,
    jit: bool,
    /// Whether the app can keep data there. It can begin with that at any time.
    apcu: bool,
}

/// What one question to [`compile`] did.
#[derive(Debug, PartialEq, Eq, Deserialize)]
pub struct Compiled {
    /// How many files are new.
    pub compiled: u64,
    /// Where the next question goes on.
    pub next: u64,
    /// Whether it came to the last file. Also a question that compiled nothing can end before.
    pub done: bool,
}

impl Cache {
    /// What a release would share with the live one, if it ran in the same PHP before the switch. The trial has its
    /// own of these.
    pub fn shares(&self) -> Option<&'static str> {
        let both = [
            (self.apcu, "the app can keep data in APCu"),
            (self.preloads, "it loads files at its start (opcache.preload)"),
        ];
        both.iter().find(|(is_so, _)| *is_so).map(|(_, what)| *what)
    }

    /// Why PHP cannot go on with `live` without a reload. `memory` is that of the server, and `sites` how many PHP
    /// sites share it.
    pub fn why_not(&self, live: &str, memory: u64, sites: u64) -> Option<String> {
        let reasons = [
            (self.full, "its OPcache is full"),
            (self.settings > 0, "its settings changed"),
            (
                self.changed > 0,
                "files that it knows, outside of the releases, changed",
            ),
            (
                self.through_current > 0,
                "the app loads files through the folder current",
            ),
            // This and what they share keep something of the old release that nobody can look into.
            (self.jit, "it compiles code for the processor (opcache.jit)"),
        ];
        let reason = reasons.iter().find(|(is_so, _)| *is_so).map(|(_, why)| *why);
        if let Some(why) = reason.or(self.shares()) {
            return Some(why.into());
        }
        // Until the next deploy, visitors load the rest of this release. Then the next one comes beside it.
        let most = |count: fn(Kept) -> u64| self.releases.values().map(|kept| count(*kept)).max().unwrap_or(0);
        let names = self.most_names.saturating_sub(self.names);
        if self.free / 2 < most(Kept::memory) || names / 2 < most(Kept::names) {
            return Some("its OPcache has too little room for the next release".into());
        }
        let older = self.releases.iter().filter(|(folder, _)| *folder != live);
        let older = older.fold(self.wasted, |sum, (_, kept)| sum.saturating_add(kept.memory()));
        let allowed = memory / SHARE / sites.max(1);
        (older > allowed).then(|| {
            format!(
                "its OPcache holds {} of older releases, and this server has room for {}",
                megabytes(older),
                megabytes(allowed)
            )
        })
    }

    /// For the log of a deploy.
    pub fn in_words(&self) -> String {
        format!(
            "its OPcache holds {} release{} and has {} of {} free",
            self.releases.len(),
            if self.releases.len() == 1 { "" } else { "s" },
            megabytes(self.free),
            megabytes(self.used.saturating_add(self.free).saturating_add(self.wasted)),
        )
    }
}

fn megabytes(bytes: u64) -> String {
    format!("{} MB", bytes / 1024 / 1024)
}

/// Puts both scripts where the PHP of every site can read them. Together, because PHP reloads once for new ones.
fn offer(host: &impl Host) -> Result<()> {
    for (path, text) in [(LOOK_PATH, LOOK), (COMPILE_PATH, COMPILE)] {
        if host.config(path)?.as_deref() != Some(text) {
            host.folder(FOLDER)?;
            host.install(path, Some(text))?;
        }
    }
    Ok(())
}

/// Lets PHP compile files of the release `next` that it has from the release `live`, for about a quarter of a second
/// and beginning with the file number `from`. It runs none of them.
pub fn compile(
    host: &impl Host,
    site: &SiteTarget,
    (live, next): (&str, &str),
    from: u64,
    limit: Duration,
) -> Result<Compiled> {
    offer(host)?;
    let values = [
        ("SOKMO_BASE", site.base_dir.as_str()),
        ("SOKMO_LIVE", live),
        ("SOKMO_NEXT", next),
        ("SOKMO_FROM", &from.to_string()),
    ];
    let said = host.php_script(&live_socket(site.slug()), COMPILE_PATH, &values, limit)?;
    serde_json::from_str(&said)
        .ok()
        .context("PHP does not say what it compiled")
}

/// Asks the PHP that visitors use, for as long as is `left`. It started at `since`.
pub fn look(host: &impl Host, site: &SiteTarget, since: u64, left: Duration) -> Result<Cache> {
    offer(host)?;
    let slug = site.slug();
    let units = "/etc/systemd/system";
    let settings = format!("{units}/{slug}-web.conf:{units}/{slug}-web.service");
    let values = [
        ("SOKMO_BASE", site.base_dir.as_str()),
        ("SOKMO_SINCE", &since.to_string()),
        ("SOKMO_SETTINGS", &settings),
    ];
    let said = host.php_script(&live_socket(slug), LOOK_PATH, &values, left.min(LIMIT))?;
    // The text can be the site's own, so it goes into no log.
    serde_json::from_str(&said)
        .ok()
        .context("PHP does not say what it holds")
}

/// systemd owns it, so no site can put another one there.
pub fn live_socket(slug: &str) -> String {
    format!("/run/{slug}-web.sock")
}

#[cfg(test)]
mod tests;
