//! The PHP values that people choose for a site, and what its PHP page shows about them. The change
//! itself is one of [`super::php_versions`].

use std::ops::RangeInclusive;

use laravel::time::Timestamp;
use serde::Serialize;
use sokmo_engine::php::room::{PhpRoom, sites_memory};
use sokmo_engine::php::settings::{self as values, PhpSettings, PhpStart};

use super::php_usage::PhpUsed;
use super::php_versions;
use crate::models::{PhpChangeState, Runtime, Server, ServerMetric, Site, SitePhpChange};

/// What differs, in words, such as "memory for one request from 128 MB to 256 MB".
pub fn changed(from: PhpSettings, to: PhpSettings) -> Vec<String> {
    fn words<T: PartialEq + ToString>(
        name: &str,
        from: Option<T>,
        to: Option<T>,
        usual: &str,
        unit: &str,
    ) -> Option<String> {
        let say = |value: &Option<T>| {
            let number = value.as_ref().map_or_else(|| usual.to_owned(), ToString::to_string);
            if number == AUTOMATIC {
                number
            } else {
                format!("{number}{unit}")
            }
        };
        (from != to).then(|| format!("{name} from {} to {}", say(&from), say(&to)))
    }
    const AUTOMATIC: &str = "automatic";
    let start = |start: Option<PhpStart>| {
        start.map(|start| match start {
            PhpStart::Ready => "always",
            PhpStart::Needed => "when needed",
        })
    };
    let memory = values::DEFAULT_MEMORY.to_string();
    let upload = values::DEFAULT_UPLOAD.to_string();
    let seconds = values::DEFAULT_SECONDS.to_string();
    let fields = values::DEFAULT_FIELDS.to_string();
    [
        words("memory for one request", from.memory, to.memory, &memory, " MB"),
        words("processes", from.processes, to.processes, AUTOMATIC, ""),
        words("processes ready", start(from.start), start(to.start), AUTOMATIC, ""),
        words("largest upload", from.upload, to.upload, &upload, " MB"),
        words("time for one request", from.seconds, to.seconds, &seconds, " s"),
        words("fields in one form", from.fields, to.fields, &fields, ""),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The values of a site, for its PHP page.
#[derive(Serialize)]
pub struct PhpValues {
    /// Only what somebody chose.
    chosen: PhpSettings,
    /// What applies without a choice.
    usual: Usual,
    limits: Limits,
    /// `None` until the server was read once.
    memory: Option<Memory>,
    /// The other sites on the server, which share its memory.
    neighbours: u64,
    /// Why nothing can change now.
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
    /// What the site really used. `None` until the server said it once.
    #[serde(skip_serializing_if = "Option::is_none")]
    used: Option<PhpUsed>,
    /// When the values changed last. What happened before says nothing about them.
    #[serde(skip_serializing_if = "Option::is_none")]
    changed_at: Option<Timestamp>,
    /// What the last change replaced.
    #[serde(skip_serializing_if = "Option::is_none")]
    before: Option<Before>,
}

#[derive(Serialize)]
struct Usual {
    memory: u16,
    processes: Option<u8>,
    start: Option<PhpStart>,
    upload: u16,
    seconds: u16,
    fields: u32,
}

#[derive(Serialize)]
struct Limits {
    memory: [u32; 2],
    processes: [u32; 2],
    upload: [u32; 2],
    seconds: [u32; 2],
    fields: [u32; 2],
}

/// In MiB.
#[derive(Serialize)]
struct Memory {
    total: u64,
    /// For the system and the database.
    kept: u64,
}

#[derive(Serialize)]
struct Before {
    settings: PhpSettings,
    actor: String,
    at: Option<Timestamp>,
}

fn ends<T: Copy + Into<u32>>(range: RangeInclusive<T>) -> [u32; 2] {
    [(*range.start()).into(), (*range.end()).into()]
}

impl PhpValues {
    /// `None` for a site that is not Laravel PHP.
    pub async fn load(site: &Site) -> laravel::Result<Option<Self>> {
        if site.runtime != Runtime::Php || site.php().is_none() {
            return Ok(None);
        }
        let others = Site::query().filter(Site::server_id.eq(site.server_id) & Site::id.ne(site.id));
        let (memory, neighbours, php_neighbours, last, used) = laravel::task::try_join!(
            total_memory(&site.server),
            others.clone().count(),
            others.filter(Site::runtime.eq(Runtime::Php)).count(),
            last_change(site.id),
            PhpUsed::load(site.id),
        )?;
        let pool = memory.map(|total| PhpRoom::new(total).pool(php_neighbours + 1));
        let chosen = site.chosen_php();
        Ok(Some(Self {
            chosen,
            usual: Usual {
                memory: values::DEFAULT_MEMORY,
                processes: pool.map(|pool| pool.processes),
                start: pool.map(|pool| if pool.ready { PhpStart::Ready } else { PhpStart::Needed }),
                upload: values::DEFAULT_UPLOAD,
                seconds: values::DEFAULT_SECONDS,
                fields: values::DEFAULT_FIELDS,
            },
            limits: Limits {
                memory: ends(values::MEMORY),
                processes: ends(values::PROCESSES),
                upload: ends(values::UPLOAD),
                seconds: ends(values::SECONDS),
                fields: ends(values::FIELDS),
            },
            memory: memory.map(|total| Memory {
                total,
                kept: total.saturating_sub(sites_memory(total).1),
            }),
            neighbours,
            problem: php_versions::cannot_choose(&site.server, site),
            used,
            changed_at: last.as_ref().and_then(|change| change.finished_at),
            before: last.and_then(|change| {
                let settings = change.from_settings?.0;
                (settings != chosen).then_some(Before {
                    settings,
                    actor: change.actor,
                    at: change.finished_at,
                })
            }),
        }))
    }
}

async fn total_memory(server: &Server) -> laravel::Result<Option<u64>> {
    const MIB: i64 = 1024 * 1024;
    let bytes: Option<Option<i64>> = ServerMetric::query()
        .filter(ServerMetric::server_id.eq(server.id))
        .order_by(ServerMetric::id.desc())
        .value(ServerMetric::mem_total_bytes)
        .await?;
    Ok(bytes.flatten().and_then(|bytes| u64::try_from(bytes / MIB).ok()))
}

async fn last_change(site_id: u64) -> laravel::Result<Option<SitePhpChange>> {
    SitePhpChange::query()
        .filter(SitePhpChange::site_id.eq(site_id) & SitePhpChange::state.eq(PhpChangeState::Done))
        .filter(SitePhpChange::to_settings.is_not_null())
        .order_by(SitePhpChange::id.desc())
        .first()
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_names_only_what_differs() {
        let none = PhpSettings::default();
        let some = PhpSettings {
            memory: Some(256),
            processes: Some(12),
            start: Some(PhpStart::Needed),
            fields: Some(5000),
            ..none
        };
        assert_eq!(
            changed(none, some),
            [
                "memory for one request from 128 MB to 256 MB",
                "processes from automatic to 12",
                "processes ready from automatic to when needed",
                "fields in one form from 1000 to 5000",
            ]
        );
        assert_eq!(
            changed(some, PhpSettings { memory: None, ..some }),
            ["memory for one request from 256 MB to 128 MB"]
        );
        assert!(changed(some, some).is_empty());
    }
}
