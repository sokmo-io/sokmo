//! Who a site refused, or would have. The server is asked while somebody looks, and the panel keeps none
//! of it, because it has addresses of visitors.

use std::collections::{BTreeMap, BTreeSet};

use laravel::time::Timestamp;
use laravel::time::civil::Date;
use laravel::time::tz::{TimeZone, TimeZoneDatabase};
use serde::Serialize;
use sokmo_engine::arrival::Network;
use sokmo_engine::protection::{self, Check, Row, Seen};

use super::site_protection::{self, Known};
use crate::models::{AllowedWhat, ProtectionMode, ProtectionNeed, Runtime, Server, Site};
use crate::services::commands::capture_data;
use crate::services::remote::Remote;

const NAMED_PATHS: usize = 5;
const NAMED_ADDRESSES: usize = 5;
/// The bars show the last two hours.
const BARS: usize = 24;
const BAR_SECONDS: u64 = 5 * 60;
/// On so many days one address makes a question.
const QUESTION_DAYS: usize = 3;

/// Asks the server of a site. `None` when it does not answer.
pub async fn ask(remote: &dyn Remote, server: &Server, site_id: u64) -> Option<Seen> {
    let read = async || -> laravel::Result<Seen> {
        let connection = remote.connect(server).await?;
        let answer = capture_data(&*connection.runner, &protection::seen(site_id)).await?;
        if !answer.succeeded {
            return Err(laravel::Error::msg(answer.last_line()));
        }
        Ok(serde_json::from_str(&answer.lines.join("\n"))?)
    };
    match read().await {
        Ok(seen) => Some(seen),
        Err(error) => {
            tracing::warn!(server_id = server.id, site_id, %error, "could not read who a site refused");
            None
        }
    }
}

/// The zone of a browser, when the time library knows it.
pub fn zone(name: Option<&str>) -> (String, TimeZone) {
    name.filter(|name| name.len() <= 64)
        .and_then(|name| Some((name.to_owned(), TimeZoneDatabase::bundled().get(name).ok()?)))
        .unwrap_or_else(|| ("UTC".to_owned(), TimeZone::UTC))
}

#[derive(Serialize)]
pub struct Answer {
    asked_at: Timestamp,
    zone: String,
    since: Timestamp,
    silence: Option<&'static str>,
    cut: bool,
    lines: Vec<Line>,
    bars: Option<Bars>,
    busiest: Vec<Busiest>,
    question: Option<Question>,
}

#[derive(Serialize)]
struct Line {
    check: Check,
    paths: Vec<String>,
    count: u64,
    addresses: Vec<String>,
    address_count: usize,
    last: Timestamp,
    /// The web server refuses it in every mode.
    always: bool,
    allow: Option<Allow>,
}

/// The body that allows it, ready to send.
#[derive(Serialize)]
#[serde(tag = "what", rename_all = "snake_case")]
enum Allow {
    Address { check: Check, addresses: Vec<String> },
    Path { path: String },
    Pages { check: Check },
}

#[derive(Serialize)]
struct Bars {
    check: Check,
    minutes: u64,
    from: Timestamp,
    counts: Vec<u64>,
}

#[derive(Serialize)]
struct Busiest {
    address: String,
    most: u64,
}

/// One address that made most of the hits of a limit, on several days: only the owner knows whether these
/// are visitors.
#[derive(Debug, Serialize)]
pub struct Question {
    check: Check,
    address: String,
    count: u64,
    days: Vec<QuestionDay>,
    hours: Vec<i8>,
    weekend: bool,
}

#[derive(Debug, Serialize)]
struct QuestionDay {
    day: Date,
    count: u64,
}

impl Answer {
    /// `site` has its server.
    pub async fn load(remote: &dyn Remote, site: &Site, zone_name: Option<&str>) -> laravel::Result<Self> {
        let (name, zone) = zone(zone_name);
        let now = laravel::now().timestamp();
        let since = match (site.protection_mode, site.protection_since) {
            (ProtectionMode::Watch, Some(since)) => since,
            _ => {
                let today = laravel::now().with_time_zone(zone.clone()).date();
                today.to_zoned_datetime(zone.clone())?.timestamp()
            }
        };
        let mut answer = Self {
            asked_at: now,
            zone: name,
            since,
            silence: None,
            cut: false,
            lines: Vec::new(),
            bars: None,
            busiest: Vec::new(),
            question: None,
        };
        let Some(seen) = ask(remote, &site.server, site.id).await else {
            answer.silence = Some("no_answer");
            return Ok(answer);
        };
        let known = Known::load(site.id).await?;
        answer.cut = seen.cut;
        let from = seconds(since);
        // A row stands for five minutes, and only its start is known.
        let rows: Vec<&Row> = seen.rows.iter().filter(|row| row.at + BAR_SECONDS > from).collect();
        answer.lines = lines(site, &known, &rows);
        let alert = site.protection_alert.as_ref().map(|alert| alert.check);
        let alert = alert.filter(|_| site.protection_needs == Some(ProtectionNeed::Alert));
        let hits = |check: Check| -> u64 { rows.iter().filter(|row| row.check == check).map(|row| row.count).sum() };
        let most = [Check::SignIn, Check::Site]
            .into_iter()
            .filter(|check| hits(*check) > 0)
            .max_by_key(|check| hits(*check));
        if let Some(check) = alert.or(most) {
            answer.bars = Some(bars(&seen, check));
            answer.busiest = busiest(&rows, check);
        }
        if site_protection::asks(site) {
            answer.question = question(&seen.rows, site_protection::counted_from(site), &zone);
        }
        Ok(answer)
    }
}

fn seconds(at: Timestamp) -> u64 {
    u64::try_from(at.as_second()).unwrap_or(0)
}

fn moment(seconds: u64) -> Timestamp {
    i64::try_from(seconds)
        .ok()
        .and_then(|seconds| Timestamp::from_second(seconds).ok())
        .unwrap_or(Timestamp::UNIX_EPOCH)
}

/// The keys with the largest numbers, the largest first.
fn largest<K: Ord + Clone>(counts: &BTreeMap<K, u64>, most: usize) -> Vec<(K, u64)> {
    let mut list: Vec<(K, u64)> = counts.iter().map(|(key, count)| (key.clone(), *count)).collect();
    list.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    list.truncate(most);
    list
}

fn lines(site: &Site, known: &Known, rows: &[&Row]) -> Vec<Line> {
    let mut groups: BTreeMap<(Check, bool), Vec<&Row>> = BTreeMap::new();
    for row in rows {
        let always = site.runtime == Runtime::Php && protection::always_refused(&row.path);
        groups.entry((row.check, always)).or_default().push(row);
    }
    let mut lines: Vec<Line> = groups
        .into_iter()
        .map(|((check, always), rows)| line(known, check, always, &rows))
        .collect();
    lines.sort_by_key(|line| std::cmp::Reverse(line.count));
    lines
}

fn line(known: &Known, check: Check, always: bool, rows: &[&Row]) -> Line {
    let mut paths: BTreeMap<String, u64> = BTreeMap::new();
    let mut addresses: BTreeMap<String, u64> = BTreeMap::new();
    for row in rows {
        *paths.entry(row.path.clone()).or_default() += row.count;
        *addresses.entry(row.address.short()).or_default() += row.count;
    }
    let names = |list: Vec<(String, u64)>| -> Vec<String> { list.into_iter().map(|(name, _)| name).collect() };
    let shown = names(largest(&addresses, NAMED_ADDRESSES));
    let is_allowed = |what: AllowedWhat, value: &str| {
        let mut allowed = known.allowed.iter();
        allowed.any(|one| one.what == what && one.check_name.engine() == check && one.value == value)
    };
    let page = (check == Check::Site).then_some(rows).and_then(one_page);
    let allow = match check {
        _ if always => None,
        _ if let Some(path) = page => (!page_is_allowed(known, &path)).then_some(Allow::Path { path }),
        Check::SecretFiles => None,
        Check::Wordpress | Check::DatabaseTools => {
            (!is_allowed(AllowedWhat::Pages, check.as_str())).then_some(Allow::Pages { check })
        }
        Check::SignIn | Check::Site => {
            let addresses: Vec<String> = shown
                .iter()
                .filter(|address| !is_allowed(AllowedWhat::Address, address))
                .cloned()
                .collect();
            (!addresses.is_empty()).then_some(Allow::Address { check, addresses })
        }
    };
    Line {
        check,
        paths: names(largest(&paths, NAMED_PATHS)),
        count: rows.iter().map(|row| row.count).sum(),
        address_count: addresses.len(),
        addresses: shown,
        last: moment(rows.iter().map(|row| row.at).max().unwrap_or(0)),
        always,
        allow,
    }
}

/// The page that over half of these requests asked for, such as one that a payment service calls. Not when
/// over half of those came from one address: to allow that address opens less. Only a page as it can be allowed.
fn one_page(rows: &[&Row]) -> Option<String> {
    let mut pages: BTreeMap<&str, BTreeMap<String, u64>> = BTreeMap::new();
    for row in rows {
        *pages
            .entry(&row.path)
            .or_default()
            .entry(row.address.short())
            .or_default() += row.count;
    }
    let all: u64 = rows.iter().map(|row| row.count).sum();
    let (path, visitors) = pages
        .into_iter()
        .find(|(_, visitors)| visitors.values().sum::<u64>() * 2 > all)?;
    let of_page: u64 = visitors.values().sum();
    let one_visitor = visitors.values().any(|count| count * 2 > of_page);
    (!one_visitor && protection::is_allowed_path(path)).then(|| path.to_owned())
}

fn page_is_allowed(known: &Known, path: &str) -> bool {
    let pages = known.allowed.iter().filter(|one| one.what == AllowedWhat::Path);
    let covers = |value: &str| match value.strip_suffix("/*") {
        Some(page) => path
            .strip_prefix(page)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/')),
        None => path == value,
    };
    pages.into_iter().any(|one| covers(&one.value))
}

fn bars(seen: &Seen, check: Check) -> Bars {
    let end = seen.read_at / BAR_SECONDS * BAR_SECONDS + BAR_SECONDS;
    let from = end.saturating_sub(BARS as u64 * BAR_SECONDS);
    let mut counts = vec![0; BARS];
    for row in seen.rows.iter().filter(|row| row.check == check && row.at >= from) {
        if let Some(count) = usize::try_from((row.at - from) / BAR_SECONDS)
            .ok()
            .and_then(|at| counts.get_mut(at))
        {
            *count += row.count;
        }
    }
    Bars {
        check,
        minutes: BAR_SECONDS / 60,
        from: moment(from),
        counts,
    }
}

fn busiest(rows: &[&Row], check: Check) -> Vec<Busiest> {
    let mut most: BTreeMap<String, u64> = BTreeMap::new();
    for row in rows.iter().filter(|row| row.check == check) {
        let known = most.entry(row.address.short()).or_default();
        *known = (*known).max(row.most);
    }
    largest(&most, NAMED_ADDRESSES)
        .into_iter()
        .map(|(address, most)| Busiest { address, most })
        .collect()
}

/// Only the sign-in limit can wait for an answer: an office behind one address signs in there on many days.
/// Those are counted in UTC, so that the question is the same for everybody. The zone is only how they look.
pub fn question(rows: &[Row], since: Timestamp, zone: &TimeZone) -> Option<Question> {
    let from = seconds(since);
    let rows: Vec<&Row> = rows
        .iter()
        .filter(|row| row.check == Check::SignIn && row.at + BAR_SECONDS > from)
        .collect();
    let all: u64 = rows.iter().map(|row| row.count).sum();
    let mut counts: BTreeMap<String, (u64, Network)> = BTreeMap::new();
    for row in &rows {
        counts.entry(row.address.short()).or_insert((0, row.address)).0 += row.count;
    }
    let (address, (count, network)) = counts.into_iter().max_by_key(|(_, (count, _))| *count)?;
    if count * 2 <= all {
        return None;
    }
    let mut days: BTreeMap<Date, u64> = BTreeMap::new();
    let mut utc_days = BTreeSet::new();
    let mut hours = BTreeSet::new();
    let mut weekend = false;
    for row in rows.iter().filter(|row| row.address == network) {
        let at = moment(row.at).to_zoned_datetime(zone.clone());
        *days.entry(at.date()).or_default() += row.count;
        utc_days.insert(moment(row.at).to_zoned_datetime(TimeZone::UTC).date());
        hours.insert(at.hour());
        weekend |= at.weekday().to_monday_zero_offset() >= 5;
    }
    (utc_days.len() >= QUESTION_DAYS).then(|| Question {
        check: Check::SignIn,
        address,
        count,
        days: days
            .into_iter()
            .map(|(day, count)| QuestionDay { day, count })
            .collect(),
        hours: hours.into_iter().collect(),
        weekend,
    })
}
