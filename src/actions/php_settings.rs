//! The PHP values that people choose for a site, and what its PHP page shows about them. The change
//! itself is one of [`super::php_versions`].

use std::ops::RangeInclusive;

use laravel::time::Timestamp;
use serde::Serialize;
use sokmo_engine::php::PhpVersion;
use sokmo_engine::php::more::{MORE, MoreSetting};
use sokmo_engine::php::room::{PhpRoom, sites_memory_beside};
use sokmo_engine::php::settings::{self as values, PhpSettings, PhpStart};

use super::php_usage::PhpUsed;
use super::{php_versions, site_redis};
use crate::models::{PhpChangeState, Runtime, Server, ServerMetric, ServerRole, Site, SitePhpChange};

/// Why these values cannot be tried, although each of them is a number from its field.
pub fn refused(from: PhpSettings, to: PhpSettings, version: PhpVersion) -> Option<String> {
    let since = values::MAX_MEMORY_SINCE;
    if version < since && to.max_memory.is_some() && from.max_memory.is_none() {
        return Some(format!(
            "The most memory a request may ask for needs PHP {since} or later."
        ));
    }
    if to.max_memory.is_some_and(|most| most < to.memory()) {
        return Some("A request may ask for no less memory than it has anyway.".into());
    }
    let (setting, _) = to
        .more
        .all()
        .find(|(setting, chosen)| chosen.is_some_and(|value| !setting.takes(value)))?;
    Some(format!(
        "{} takes {} to {}.",
        setting.name,
        say_more(setting, setting.least),
        say_more(setting, setting.most)
    ))
}

fn say_more(setting: &MoreSetting, value: u32) -> String {
    match (setting.switch, value) {
        (true, 1) => "on".into(),
        (_, 0) => "off".into(),
        _ => format!("{value} {}", setting.unit).trim_end().to_owned(),
    }
}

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
    let most = |settings: PhpSettings| settings.max_memory.map_or("off".into(), |most| format!("{most} MB"));
    let job = |settings: PhpSettings| {
        settings
            .job_memory
            .map_or("no limit".into(), |most| format!("{most} MB"))
    };
    let commands = |settings: PhpSettings| if settings.block_commands { "blocked" } else { "allowed" };
    let mut more = Vec::new();
    if from.max_memory != to.max_memory {
        more.push(format!(
            "most memory a request may ask for from {} to {}",
            most(from),
            most(to)
        ));
    }
    if from.job_memory != to.job_memory {
        more.push(format!("memory for one job from {} to {}", job(from), job(to)));
    }
    if from.block_commands != to.block_commands {
        more.push(format!(
            "system commands from web pages from {} to {}",
            commands(from),
            commands(to)
        ));
    }
    for ((setting, old), (_, new)) in from.more.all().zip(to.more.all()) {
        if old != new {
            let say = |chosen: Option<u32>| say_more(setting, chosen.unwrap_or(setting.usual));
            more.push(format!("{} from {} to {}", lower(setting.name), say(old), say(new)));
        }
    }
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
    .chain(more)
    .collect()
}

/// What somebody chose, each in a word or two, for a row of a list.
pub fn chosen_names(chosen: PhpSettings) -> Vec<String> {
    let more = chosen.more.all().filter(|(_, value)| value.is_some());
    [
        chosen.memory.map(|_| "memory"),
        chosen.max_memory.map(|_| "most memory"),
        chosen.job_memory.map(|_| "job memory"),
        chosen.processes.map(|_| "processes"),
        chosen.start.map(|_| "start"),
        chosen.upload.map(|_| "upload"),
        chosen.seconds.map(|_| "time"),
        chosen.fields.map(|_| "form fields"),
        chosen.block_commands.then_some("commands"),
    ]
    .into_iter()
    .flatten()
    .map(String::from)
    .chain(more.map(|(setting, _)| lower(setting.name)))
    .collect()
}

fn lower(name: &str) -> String {
    name.chars()
        .take(1)
        .flat_map(char::to_lowercase)
        .chain(name.chars().skip(1))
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
    /// The first PHP version with a hard limit for memory, when the site runs an older one.
    #[serde(skip_serializing_if = "Option::is_none")]
    max_memory_since: Option<PhpVersion>,
    /// The functions that a site can lose for its web pages.
    commands: [&'static str; 7],
    /// The values that few apps need.
    more: &'static [MoreSetting],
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
    /// When the values of the web pages changed last. What happened before says nothing about them.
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
    max_memory: [u32; 2],
    job_memory: [u32; 2],
}

/// In MiB.
#[derive(Serialize)]
struct Memory {
    total: u64,
    /// For the system, the panel, the database and every Redis.
    kept: u64,
    database: bool,
    panel: bool,
    redis: bool,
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
        let Some(version) = site.php().filter(|_| site.runtime == Runtime::Php) else {
            return Ok(None);
        };
        let others = Site::query().filter(Site::server_id.eq(site.server_id) & Site::id.ne(site.id));
        let (memory, other, redis, neighbours, php_neighbours, changes, mut used) = laravel::task::try_join!(
            total_memory(&site.server),
            site.server.second_program(),
            site_redis::kept_free(site.server_id),
            others.clone().count(),
            others.filter(Site::runtime.eq(Runtime::Php)).count(),
            last_changes(site.id),
            PhpUsed::load(site.id),
        )?;
        let change = pages_change(&changes);
        let changed_at = change.and_then(|change| change.finished_at);
        if let Some(used) = &mut used {
            used.changed(change);
        }
        let panel = site.server.runs_panel;
        let pool = memory.map(|total| PhpRoom::beside_redis(total, other, redis, panel).pool(php_neighbours + 1));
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
                max_memory: ends(values::MAX_MEMORY),
                job_memory: ends(values::JOB_MEMORY),
            },
            max_memory_since: Some(values::MAX_MEMORY_SINCE).filter(|since| version < *since),
            commands: values::COMMANDS,
            more: &MORE,
            memory: memory.map(|total| Memory {
                total,
                kept: total.min(total.saturating_sub(sites_memory_beside(total, other, panel).1) + redis),
                database: site.server.role != ServerRole::App,
                panel,
                redis: redis > 0,
            }),
            neighbours,
            problem: php_versions::cannot_choose(&site.server, site),
            used,
            changed_at,
            before: changes.into_iter().next().and_then(|change| {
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

/// In MiB, from the newest reading.
pub async fn total_memory(server: &Server) -> laravel::Result<Option<u64>> {
    const MIB: i64 = 1024 * 1024;
    let bytes: Option<Option<i64>> = ServerMetric::query()
        .filter(ServerMetric::server_id.eq(server.id))
        .order_by(ServerMetric::captured_at.desc())
        .order_by(ServerMetric::id.desc())
        .value(ServerMetric::mem_total_bytes)
        .await?;
    Ok(bytes.flatten().and_then(|bytes| u64::try_from(bytes / MIB).ok()))
}

/// The newest first.
pub(super) async fn last_changes(site_id: u64) -> laravel::Result<Vec<SitePhpChange>> {
    SitePhpChange::query()
        .filter(SitePhpChange::site_id.eq(site_id) & SitePhpChange::state.eq(PhpChangeState::Done))
        .filter(SitePhpChange::to_settings.is_not_null())
        .order_by(SitePhpChange::id.desc())
        .limit(20)
        .get()
        .await
}

/// A limit for background work is no change for web pages.
pub(super) fn pages_change(changes: &[SitePhpChange]) -> Option<&SitePhpChange> {
    changes.iter().find(|change| !change.only_jobs())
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

        let limit = |megabytes| PhpSettings {
            job_memory: megabytes,
            ..none
        };
        assert_eq!(
            changed(none, limit(Some(256))),
            ["memory for one job from no limit to 256 MB"]
        );
        assert_eq!(
            changed(limit(Some(256)), none),
            ["memory for one job from 256 MB to no limit"]
        );

        let more = |text| serde_json::from_str::<PhpSettings>(text).unwrap();
        let some = more(
            r#"{"max_memory":512,"block_commands":true,"more":{"request_terminate_timeout":300,"allow_url_fopen":0}}"#,
        );
        assert_eq!(
            changed(none, some),
            [
                "most memory a request may ask for from off to 512 MB",
                "system commands from web pages from allowed to blocked",
                "end a request after from off to 300 s",
                "open web addresses like files from on to off",
            ]
        );
        let other = more(r#"{"more":{"request_terminate_timeout":60}}"#);
        assert_eq!(changed(some, other)[2], "end a request after from 300 s to 60 s");
    }

    #[test]
    fn what_cannot_work_is_refused_with_its_reason() {
        let no = |text, version| refused(PhpSettings::default(), serde_json::from_str(text).unwrap(), version);
        let hard = r#"{"max_memory":512}"#;
        assert_eq!(no(hard, PhpVersion::V8_5), None);
        assert!(no(hard, PhpVersion::V8_4).unwrap().contains("needs PHP 8.5 or later"));
        // It was chosen on a newer version, and waits for the next one.
        let kept: PhpSettings = serde_json::from_str(hard).unwrap();
        let other = PhpSettings {
            seconds: Some(60),
            ..kept
        };
        assert_eq!(refused(kept, other, PhpVersion::V8_4), None);
        assert!(no(r#"{"max_memory":64}"#, PhpVersion::V8_5).is_some());
        assert_eq!(
            no(r#"{"more":{"max_file_uploads":501}}"#, PhpVersion::V8_3).unwrap(),
            "Files in one upload takes 1 to 500."
        );
    }
}
