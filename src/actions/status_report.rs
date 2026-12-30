//! What a status page says about its sites. [`Report`] is the whole public answer: the page, the JSON
//! and the badge are made from it, so nothing else about a site can reach a visitor.

use std::collections::HashMap;

use laravel::db;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::time::{Dates, Timestamp};
use serde::Serialize;

use crate::actions::incidents::{INCIDENT_DAYS, MOST_NOTES, silent_since};
use crate::models::{IncidentNote, IncidentState, SiteIncident, UPTIME_DAYS};

/// A slower answer than this, as the middle of the last checks, makes a site degraded.
pub const SLOW_MS: i32 = 2_000;

/// How many of the newest checks decide how a site is now.
const RECENT_CHECKS: i64 = 10;

/// A page shows the newest incidents only, so a site that goes up and down all day stays readable.
pub const INCIDENTS_SHOWN: u64 = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Operational,
    Degraded,
    Down,
    /// Sokmo did not check, so it does not know.
    NoData,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Operational => "Operational",
            Self::Degraded => "Degraded",
            Self::Down => "Down",
            Self::NoData => "No data",
        }
    }
}

/// A site as the page lists it. `domain` is set only when the owner shows it.
#[derive(Clone, Debug)]
pub struct Listed {
    pub site_id: u64,
    pub name: String,
    pub domain: Option<String>,
    pub group: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub name: String,
    pub state: State,
    pub headline: String,
    pub updated_at: Timestamp,
    pub sites: Vec<SiteReport>,
    pub incidents: Vec<IncidentReport>,
}

#[derive(Debug, Serialize)]
pub struct SiteReport {
    #[serde(skip)]
    pub site_id: u64,
    #[serde(skip)]
    pub group: Option<String>,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    pub state: State,
    /// Of all checks in the last 90 days, or `None` without any.
    pub uptime_percent: Option<f64>,
    /// Oldest first, in UTC.
    pub days: Vec<Day>,
}

#[derive(Debug, Serialize)]
pub struct Day {
    #[serde(skip)]
    pub checks: i64,
    #[serde(skip)]
    pub passed: i64,
    pub date: Date,
    pub state: State,
    pub percent: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct IncidentReport {
    #[serde(skip)]
    pub id: Uuid,
    #[serde(skip)]
    pub site_id: u64,
    #[serde(skip)]
    pub automatic: bool,
    pub site: String,
    pub title: String,
    pub state: Progress,
    pub started_at: Timestamp,
    pub ended_at: Option<Timestamp>,
    pub duration_seconds: i64,
    pub notes: Vec<NoteReport>,
}

#[derive(Debug, Serialize)]
pub struct NoteReport {
    pub state: IncidentState,
    pub text: String,
    pub at: Timestamp,
}

/// Where an incident stands: what the last note says, until it ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Progress {
    Ongoing,
    Investigating,
    Identified,
    Monitoring,
    Resolved,
}

impl Progress {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ongoing => "Ongoing",
            Self::Investigating => "Investigating",
            Self::Identified => "Identified",
            Self::Monitoring => "Monitoring",
            Self::Resolved => "Resolved",
        }
    }
}

impl From<IncidentState> for Progress {
    fn from(state: IncidentState) -> Self {
        match state {
            IncidentState::Investigating => Self::Investigating,
            IncidentState::Identified => Self::Identified,
            IncidentState::Monitoring => Self::Monitoring,
            IncidentState::Resolved => Self::Resolved,
        }
    }
}

/// An incident with its notes, oldest first.
pub struct Told {
    pub incident: SiteIncident,
    pub notes: Vec<IncidentNote>,
}

impl Told {
    pub fn progress(&self, now: Timestamp) -> Progress {
        if self.incident.ended_by(now).is_some() {
            return Progress::Resolved;
        }
        self.notes.last().map_or(Progress::Ongoing, |note| note.state.into())
    }

    pub fn title(&self, site: &str, now: Timestamp) -> String {
        match &self.incident.title {
            Some(title) => title.clone(),
            None if self.incident.ended_by(now).is_some() => format!("{site} was down"),
            None => format!("{site} is down"),
        }
    }

    pub fn seconds(&self, now: Timestamp) -> i64 {
        let end = self.incident.ended_by(now).unwrap_or(now);
        end.duration_since(self.incident.started_at).as_secs().max(0)
    }
}

impl Report {
    /// Five queries, however many sites the page lists.
    pub async fn build(name: &str, listed: &[Listed]) -> laravel::Result<Self> {
        let now = laravel::now().timestamp();
        let ids: Vec<u64> = listed.iter().map(|site| site.site_id).collect();
        let states = states(&ids).await?;
        let mut days = uptime_days(&ids).await?;

        let sites: Vec<SiteReport> = listed
            .iter()
            .map(|site| {
                let (uptime_percent, days) = days.remove(&site.site_id).unwrap_or_default();
                SiteReport {
                    site_id: site.site_id,
                    group: site.group.clone(),
                    name: site.name.clone(),
                    domain: site.domain.clone(),
                    state: states.get(&site.site_id).copied().unwrap_or(State::NoData),
                    uptime_percent,
                    days,
                }
            })
            .collect();

        let incidents = incidents(listed, INCIDENTS_SHOWN).await?;
        let now_each: Vec<(&str, State)> = sites.iter().map(|site| (site.name.as_str(), site.state)).collect();
        Ok(Self {
            name: name.to_owned(),
            state: overall(&now_each),
            headline: headline(&now_each),
            updated_at: now,
            sites,
            incidents,
        })
    }
}

/// The newest incidents of the listed sites, as [`history`] orders them.
pub async fn incidents(listed: &[Listed], limit: u64) -> laravel::Result<Vec<IncidentReport>> {
    let now = laravel::now().timestamp();
    let ids: Vec<u64> = listed.iter().map(|site| site.site_id).collect();
    let names: HashMap<u64, &str> = listed.iter().map(|site| (site.site_id, site.name.as_str())).collect();
    Ok(history(&ids, limit)
        .await?
        .into_iter()
        .map(|told| {
            let site = names.get(&told.incident.site_id).copied().unwrap_or_default();
            IncidentReport {
                id: told.incident.public_id,
                site_id: told.incident.site_id,
                automatic: told.incident.automatic,
                title: told.title(site, now),
                state: told.progress(now),
                started_at: told.incident.started_at,
                ended_at: told.incident.ended_by(now),
                duration_seconds: told.seconds(now),
                site: site.to_owned(),
                notes: told
                    .notes
                    .into_iter()
                    .map(|note| NoteReport {
                        state: note.state,
                        text: note.body,
                        at: note.created_at,
                    })
                    .collect(),
            }
        })
        .collect())
}

/// The worst state wins, and an unknown one is worse than a good one.
pub fn overall(sites: &[(&str, State)]) -> State {
    [State::Down, State::Degraded, State::NoData]
        .into_iter()
        .find(|state| sites.iter().any(|(_, site)| site == state))
        .unwrap_or(if sites.is_empty() {
            State::NoData
        } else {
            State::Operational
        })
}

/// The one line a visitor came for. The names stand where singular and plural ones both fit.
pub fn headline(sites: &[(&str, State)]) -> String {
    let state = overall(sites);
    let affected = affected(sites, state);
    let who = match affected.as_slice() {
        [] => return "No sites to show yet".to_owned(),
        [_] | [_, _] => and(&affected),
        _ => format!("{} sites", affected.len()),
    };
    match state {
        State::Operational => "All systems operational".to_owned(),
        State::Degraded => format!("Problems with {who}"),
        State::Down => format!("Down now: {who}"),
        State::NoData => format!("No data for {who}"),
    }
}

/// The sites in this state, in the order of the page.
pub fn affected<'a>(sites: &[(&'a str, State)], state: State) -> Vec<&'a str> {
    sites
        .iter()
        .filter(|(_, site)| *site == state)
        .map(|(name, _)| *name)
        .collect()
}

/// "Shop, Blog and Docs".
pub fn and(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [name] => (*name).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

#[derive(db::FromRow)]
struct Check {
    site_id: i64,
    status_code: i32,
    response_ms: Option<i32>,
    checked_at: Timestamp,
}

#[derive(db::FromRow)]
struct Trouble {
    site_id: i64,
    automatic: bool,
    last_failed_at: Option<Timestamp>,
    ended_at: Option<Timestamp>,
}

/// How each site is now.
pub async fn states(site_ids: &[u64]) -> laravel::Result<HashMap<u64, State>> {
    if site_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let now = laravel::now().timestamp();
    let silent = silent_since(now);
    let ids = array(site_ids);
    let checks = db::query!(
        "SELECT s.id AS site_id, c.status_code, c.response_ms, c.checked_at
         FROM unnest({ids}::bigint[]) AS s(id)
         CROSS JOIN LATERAL (
            SELECT id, status_code, response_ms, checked_at FROM health_checks
            WHERE site_id = s.id AND checked_at <= {now} ORDER BY checked_at DESC, id DESC LIMIT {RECENT_CHECKS}
         ) AS c
         ORDER BY s.id, c.checked_at DESC, c.id DESC"
    )
    .select_as::<Check>()
    .await?;
    let ids = array(site_ids);
    let troubles = db::query!(
        "SELECT site_id, automatic, last_failed_at, ended_at FROM site_incidents
         WHERE site_id = ANY({ids}::bigint[])
           AND (ended_at IS NULL OR (automatic AND ended_at >= {silent}::timestamp - interval '1 hour'))"
    )
    .select_as::<Trouble>()
    .await?;

    Ok(site_ids
        .iter()
        .map(|&id| {
            let of = |site_id: i64| u64::try_from(site_id) == Ok(id);
            let checks: Vec<&Check> = checks.iter().filter(|check| of(check.site_id)).collect();
            let troubles: Vec<&Trouble> = troubles.iter().filter(|trouble| of(trouble.site_id)).collect();
            (id, state_now(&checks, &troubles, silent))
        })
        .collect())
}

/// `checks` are the newest first.
fn state_now(checks: &[&Check], troubles: &[&Trouble], silent: Timestamp) -> State {
    let Some(newest) = checks.first().filter(|check| check.checked_at >= silent) else {
        return State::NoData;
    };
    let open = |trouble: &&&Trouble| trouble.ended_at.is_none();
    let down = troubles
        .iter()
        .filter(open)
        .any(|trouble| trouble.automatic && trouble.last_failed_at.is_some_and(|last| last >= silent));
    if down {
        return State::Down;
    }
    if newest.status_code != 200 || troubles.iter().filter(open).any(|trouble| !trouble.automatic) {
        return State::Degraded;
    }

    // Failures of an incident that ended say nothing about the site after it.
    let ended = troubles.iter().filter_map(|trouble| trouble.ended_at).max();
    let since: Vec<&&Check> = checks
        .iter()
        .filter(|check| ended.is_none_or(|ended| check.checked_at >= ended))
        .collect();
    let failed = since.iter().filter(|check| check.status_code != 200).count();
    let mut answers: Vec<i32> = since
        .iter()
        .filter(|check| check.status_code == 200)
        .filter_map(|check| check.response_ms)
        .collect();
    answers.sort_unstable();
    let slow = answers.len() >= 3 && answers[answers.len() / 2] > SLOW_MS;
    if failed >= 2 || slow {
        State::Degraded
    } else {
        State::Operational
    }
}

#[derive(db::FromRow)]
struct DayCount {
    site_id: i64,
    day: Date,
    checks: i64,
    passed: i64,
}

type Uptime = (Option<f64>, Vec<Day>);

/// Each site's percentage and days over the last [`UPTIME_DAYS`].
pub async fn uptime_days(site_ids: &[u64]) -> laravel::Result<HashMap<u64, Uptime>> {
    let first = laravel::now().date().minus((UPTIME_DAYS - 1).days());
    let ids = array(site_ids);
    let counts: HashMap<(i64, Date), (i64, i64)> = db::query!(
        "SELECT site_id, day, checks, passed FROM site_uptime_days
         WHERE site_id = ANY({ids}::bigint[]) AND day >= {first} AND checks > 0"
    )
    .select_as::<DayCount>()
    .await?
    .into_iter()
    .map(|count| ((count.site_id, count.day), (count.checks, count.passed)))
    .collect();

    site_ids
        .iter()
        .map(|&id| {
            let key = i64::try_from(id)?;
            let (mut checks, mut passed) = (0, 0);
            let days = (0..UPTIME_DAYS)
                .map(|offset| {
                    let date = first.plus(offset.days());
                    let count = counts.get(&(key, date));
                    if let Some((of, good)) = count {
                        checks += of;
                        passed += good;
                    }
                    let &(checks, passed) = count.unwrap_or(&(0, 0));
                    let percent = percent(passed, checks);
                    Day {
                        checks,
                        passed,
                        date,
                        state: day_state(percent),
                        percent,
                    }
                })
                .collect();
            Ok((id, (percent(passed, checks), days)))
        })
        .collect()
}

/// The steps of the uptime calendar in the panel.
fn day_state(percent: Option<f64>) -> State {
    match percent {
        None => State::NoData,
        Some(percent) if percent >= 99.9 => State::Operational,
        Some(percent) if percent >= 99.0 => State::Degraded,
        Some(_) => State::Down,
    }
}

/// Rounded down to two decimals, so 100% means that every check passed.
pub fn percent(passed: i64, checks: i64) -> Option<f64> {
    (checks > 0).then(|| (passed * 10_000 / checks) as f64 / 100.0)
}

/// A page shows the newest notes up to this size: some thousands of usual ones. It stands in the memory of the
/// panel while people read it. The newest note of each incident is always there: it says how far the work is.
const NOTES_BYTES: i64 = 1024 * 1024;

/// Notes of an open incident that are always there, and that a visitor reads without a press.
pub const OPEN_NOTES: usize = 3;

/// At most `limit` of the sites' incidents of the last [`INCIDENT_DAYS`] with their notes: open ones first, then
/// the ones that ended last.
pub async fn history(site_ids: &[u64], limit: u64) -> laravel::Result<Vec<Told>> {
    let since = laravel::now().minus(INCIDENT_DAYS.days()).timestamp();
    let incidents = SiteIncident::query()
        .filter(SiteIncident::site_id.is_in(site_ids))
        .filter(SiteIncident::ended_at.is_null() | SiteIncident::ended_at.ge(since))
        .order_by(SiteIncident::ended_at.desc())
        .order_by(SiteIncident::started_at.desc())
        .limit(limit)
        .get()
        .await?;
    let ids = array(incidents.iter().map(|incident| incident.id));
    let open = array(
        incidents
            .iter()
            .filter(|incident| incident.ended_at.is_none())
            .map(|incident| incident.id),
    );
    let (most, first) = (i64::try_from(MOST_NOTES)?, i64::try_from(OPEN_NOTES)?);
    let mut notes: HashMap<u64, Vec<IncidentNote>> = HashMap::new();
    for note in db::query!(
        "SELECT * FROM incident_notes WHERE id IN (
            SELECT id FROM (
                SELECT id, incident_id, row_number() OVER (PARTITION BY incident_id ORDER BY id DESC) AS place,
                    sum(octet_length(body)) OVER (ORDER BY id DESC) AS size
                FROM incident_notes WHERE incident_id = ANY({ids}::bigint[])
            ) AS newest WHERE place = 1 OR (place <= {most} AND size <= {NOTES_BYTES})
                OR (place <= {first} AND incident_id = ANY({open}::bigint[]))
        ) ORDER BY id"
    )
    .select_as::<IncidentNote>()
    .await?
    {
        notes.entry(note.incident_id).or_default().push(note);
    }
    Ok(incidents
        .into_iter()
        .map(|incident| Told {
            notes: notes.remove(&incident.id).unwrap_or_default(),
            incident,
        })
        .collect())
}

/// Ids as a PostgreSQL array.
pub(super) fn array(ids: impl IntoIterator<Item = impl ToString>) -> String {
    let ids: Vec<String> = ids.into_iter().map(|id| id.to_string()).collect();
    format!("{{{}}}", ids.join(","))
}

/// "2 hours 5 minutes", for a visitor who wants to know how long it took.
pub fn duration(seconds: i64) -> String {
    let unit = |count: i64, unit: &str| match count {
        0 => String::new(),
        1 => format!("1 {unit}"),
        _ => format!("{count} {unit}s"),
    };
    let minutes = seconds / 60;
    let (big, small) = match minutes {
        0 => return "less than a minute".to_owned(),
        1..60 => (unit(minutes, "minute"), String::new()),
        60..1440 => (unit(minutes / 60, "hour"), unit(minutes % 60, "minute")),
        _ => (unit(minutes / 1440, "day"), unit(minutes % 1440 / 60, "hour")),
    };
    format!("{big} {small}").trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(minute: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + minute * 60).expect("a valid time")
    }

    /// Checks of the last minutes, newest first, seen from minute 0.
    fn state(answers: &[(i32, i32)], troubles: &[Trouble]) -> State {
        let checks: Vec<Check> = answers
            .iter()
            .zip(0..)
            .map(|(&(status_code, ms), minute)| Check {
                site_id: 1,
                status_code,
                response_ms: (status_code != 0).then_some(ms),
                checked_at: at(-minute),
            })
            .collect();
        state_now(
            &checks.iter().collect::<Vec<_>>(),
            &troubles.iter().collect::<Vec<_>>(),
            at(-5),
        )
    }

    fn trouble(automatic: bool, last_failed_at: i64, ended_at: Option<i64>) -> Trouble {
        Trouble {
            site_id: 1,
            automatic,
            last_failed_at: automatic.then(|| at(last_failed_at)),
            ended_at: ended_at.map(at),
        }
    }

    #[test]
    fn the_newest_checks_decide_the_state() {
        let good = (200, 80);
        assert_eq!(state(&[], &[]), State::NoData);
        assert_eq!(state(&[good, good, good], &[]), State::Operational);
        assert_eq!(state(&[(502, 80), good, good], &[]), State::Degraded);
        assert_eq!(state(&[good, (0, 0), good, good], &[]), State::Operational);
        assert_eq!(state(&[good, (0, 0), good, (502, 80)], &[]), State::Degraded);
        assert_eq!(state(&[(200, 2_400), (200, 2_100), good], &[]), State::Degraded);
        assert_eq!(state(&[(200, 2_400), good, good], &[]), State::Operational);
    }

    #[test]
    fn incidents_decide_before_the_checks() {
        let good = (200, 80);
        let bad = (0, 0);
        assert_eq!(state(&[bad, bad, bad], &[trouble(true, 0, None)]), State::Down);
        assert_eq!(state(&[good, good], &[trouble(false, 0, None)]), State::Degraded);
        // It just came back: the failures belong to the incident that ended.
        assert_eq!(
            state(&[good, bad, bad, bad], &[trouble(true, -1, Some(0))]),
            State::Operational
        );
    }

    #[test]
    fn the_headline_names_the_worst_state() {
        use State::{Degraded, Down, NoData, Operational};
        for (sites, expected) in [
            (vec![("Shop", Operational)], "All systems operational"),
            (vec![("Shop", Down), ("Blog", Degraded)], "Down now: Shop"),
            (vec![("Shop", Down), ("Payments", Down)], "Down now: Shop and Payments"),
            (vec![("Shop", Down); 3], "Down now: 3 sites"),
            (vec![("Shop", NoData), ("Blog", Degraded)], "Problems with Blog"),
            (vec![("Shop", Degraded); 4], "Problems with 4 sites"),
            (vec![("Shop", NoData), ("Blog", Operational)], "No data for Shop"),
            (vec![], "No sites to show yet"),
        ] {
            assert_eq!(headline(&sites), expected);
        }
    }

    #[test]
    fn a_full_hundred_means_every_check_passed() {
        assert_eq!(percent(1439, 1440), Some(99.93));
        assert_eq!(percent(129_599, 129_600), Some(99.99));
        assert_eq!(percent(5, 5), Some(100.0));
        assert_eq!(percent(0, 0), None);
        assert_eq!(day_state(percent(1439, 1440)), State::Operational);
        assert_eq!(day_state(percent(1430, 1440)), State::Degraded);
        assert_eq!(day_state(percent(1420, 1440)), State::Down);
        assert_eq!(day_state(None), State::NoData);
    }

    #[test]
    fn durations_read_like_words() {
        for (seconds, expected) in [
            (20, "less than a minute"),
            (60, "1 minute"),
            (7_500, "2 hours 5 minutes"),
            (3_600, "1 hour"),
            (97_200, "1 day 3 hours"),
        ] {
            assert_eq!(duration(seconds), expected);
        }
    }
}
