//! The HTML of a status page, from a [`Report`] and the owner's [`Look`].

use laravel::prelude::*;
use laravel::time::civil::Date;
use laravel::time::tz::TimeZone;
use laravel::time::{Dates, Timestamp};
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::{HISTORY_SHOWN, Links};
use crate::actions::incidents::INCIDENT_DAYS;
use crate::actions::status_colour::{Brand, Colour};
use crate::actions::status_pages::Look;
use crate::actions::status_report::{
    self, Day, IncidentReport, NoteReport, OPEN_NOTES, Progress, Report, SiteReport, State, affected, duration,
};
use crate::models::{ImageKind, PageLayout, PageLink, PageTheme, StatusPage, UPTIME_DAYS};

/// A page shows this many days at once.
pub const PERIOD_DAYS: i64 = 30;

/// How many days ago a period can end. Together they are all the days Sokmo keeps.
pub const PERIODS: [i64; 3] = [0, PERIOD_DAYS, 2 * PERIOD_DAYS];
const _: () = assert!(PERIODS.len() as i64 * PERIOD_DAYS == UPTIME_DAYS);

/// Groups without a problem start closed on a page with more sites than this.
const OPEN_UP_TO: usize = 8;

/// The first page tells about incidents that ended in the last days. The history page has the rest.
const RECENT_DAYS: i64 = 7;

/// An image as a page shows it.
#[derive(Clone, Debug)]
pub struct Picture {
    pub kind: ImageKind,
    /// `None` in a preview: the panel puts in the file that is not saved yet.
    pub src: Option<String>,
    pub version: String,
    pub width: i32,
    pub height: i32,
    pub clear_on_light: bool,
    pub clear_on_dark: bool,
}

pub struct Rendered {
    pub html: Vec<String>,
    pub style: Option<String>,
}

/// What stands around the content, the same on every page of a brand.
#[derive(Serialize)]
struct Frame<'a> {
    /// Changes when something outside `#status` does, so an open page knows to load again.
    version: String,
    theme: PageTheme,
    layout: &'static str,
    bars: bool,
    uptime: bool,
    past_incidents: bool,
    style: Option<&'a str>,
    icon: Option<&'a str>,
    logo: Option<Logo<'a>>,
    links: &'a [PageLink],
    intro: Option<&'a str>,
    /// `None` in a preview, which has no address: its links go nowhere.
    paths: Option<&'a Links>,
    indexable: bool,
}

#[derive(Serialize)]
struct Logo<'a> {
    kind: ImageKind,
    src: Option<&'a str>,
    width: i32,
    height: i32,
    /// Another picture for visitors in dark mode.
    dark: Option<DarkLogo<'a>>,
    /// Where the logo needs a plate behind it to be seen.
    plate_on_light: bool,
    plate_on_dark: bool,
}

#[derive(Serialize)]
struct DarkLogo<'a> {
    kind: ImageKind,
    src: Option<&'a str>,
}

impl<'a> Logo<'a> {
    fn new(pictures: &'a [Picture], theme: PageTheme) -> Option<Self> {
        let of = |kind| pictures.iter().find(|picture| picture.kind == kind);
        let light = of(ImageKind::Logo)?;
        let dark = of(ImageKind::LogoDark).unwrap_or(light);
        let (shown, other) = match theme {
            PageTheme::System => (light, Some(dark).filter(|dark| dark.kind != light.kind)),
            PageTheme::Light => (light, None),
            PageTheme::Dark => (dark, None),
        };
        Some(Self {
            kind: shown.kind,
            src: shown.src.as_deref(),
            width: shown.width,
            height: shown.height,
            dark: other.map(|dark| DarkLogo {
                kind: dark.kind,
                src: dark.src.as_deref(),
            }),
            // A logo that no ground suits was drawn for white paper.
            plate_on_light: !light.clear_on_light && light.clear_on_dark,
            plate_on_dark: !dark.clear_on_dark,
        })
    }
}

impl<'a> Frame<'a> {
    fn new(
        look: &'a Look,
        pictures: &'a [Picture],
        style: Option<&'a str>,
        paths: Option<&'a Links>,
        indexable: bool,
    ) -> Self {
        let icon = pictures.iter().find(|picture| picture.kind == ImageKind::Icon);
        let outside = format!(
            "{:?} {:?} {} {} {style:?} {:?}",
            look.layout,
            look.theme,
            look.show_bars,
            look.show_uptime,
            icon.map(|icon| &icon.version)
        );
        Self {
            version: hex::encode(&Sha256::digest(outside)[..6]),
            theme: look.theme,
            layout: match look.layout {
                PageLayout::Classic => "classic",
                PageLayout::Compact => "compact",
                PageLayout::Cards => "cards",
            },
            bars: look.show_bars,
            uptime: look.show_uptime,
            past_incidents: look.show_past_incidents,
            style,
            icon: icon.and_then(|icon| icon.src.as_deref()),
            logo: Logo::new(pictures, look.theme),
            links: &look.links,
            intro: look.intro.as_deref(),
            paths,
            indexable,
        }
    }
}

/// The brand's variables. Made from numbers only, never from what the owner typed.
fn style(look: &Look) -> Option<String> {
    let accent = Colour::parse(look.accent.as_deref()?)?;
    Some(Brand::new(accent).css(look.theme))
}

#[derive(Serialize)]
struct Moment {
    iso: String,
    text: String,
}

impl Moment {
    fn new(at: Timestamp) -> Self {
        Self {
            iso: at.to_string(),
            text: at.strftime("%-d %b %Y, %H:%M UTC").to_string(),
        }
    }
}

#[derive(Serialize)]
struct Period {
    label: String,
    earlier: Option<Step>,
    later: Option<Step>,
}

#[derive(Serialize)]
struct Step {
    ago: i64,
    label: String,
}

impl Period {
    fn new(ago: i64, today: Date) -> Self {
        let label = |ago: i64| {
            let day = |ago: i64| today.minus(ago.days()).strftime("%-d %b").to_string();
            format!("{} to {}", day(ago + PERIOD_DAYS - 1), day(ago))
        };
        let step = |ago: i64| PERIODS.contains(&ago).then(|| Step { ago, label: label(ago) });
        Self {
            label: label(ago),
            earlier: step(ago + PERIOD_DAYS),
            later: step(ago - PERIOD_DAYS),
        }
    }
}

#[derive(Serialize)]
struct DayView {
    state: State,
    label: String,
}

#[derive(Serialize)]
struct SiteView<'a> {
    name: &'a str,
    domain: Option<&'a str>,
    state: State,
    state_label: &'static str,
    uptime: Option<String>,
    summary: String,
    days: Vec<DayView>,
}

#[derive(Serialize)]
struct GroupView<'a> {
    name: Option<&'a str>,
    count: String,
    open: bool,
    state: State,
    state_label: &'static str,
    days: Vec<State>,
    sites: Vec<SiteView<'a>>,
}

#[derive(Serialize)]
struct NoteView<'a> {
    state: &'static str,
    text: &'a str,
    at: Moment,
}

impl<'a> From<&'a NoteReport> for NoteView<'a> {
    fn from(note: &'a NoteReport) -> Self {
        Self {
            state: Progress::from(note.state).label(),
            text: &note.text,
            at: Moment::new(note.at),
        }
    }
}

#[derive(Serialize)]
struct IncidentView<'a> {
    id: String,
    /// Only when the title does not name it already.
    site: Option<&'a str>,
    title: &'a str,
    ongoing: bool,
    /// What the icon and its colour say.
    tone: State,
    state: &'static str,
    started: Moment,
    duration: String,
    /// The newest first.
    notes: Vec<NoteView<'a>>,
    /// Older notes, folded.
    earlier: Vec<NoteView<'a>>,
}

impl<'a> IncidentView<'a> {
    fn new(incident: &'a IncidentReport, one_site: bool) -> Self {
        let ongoing = incident.ended_at.is_none();
        let mut notes: Vec<NoteView> = incident.notes.iter().rev().map(NoteView::from).collect();
        let shown = if ongoing { OPEN_NOTES } else { 1 };
        let earlier = notes.split_off(shown.min(notes.len()));
        Self {
            id: incident.id.to_string(),
            site: Some(incident.site.as_str()).filter(|site| !one_site && !incident.title.contains(site)),
            title: &incident.title,
            ongoing,
            tone: match (ongoing, incident.automatic) {
                (false, _) => State::Operational,
                (true, true) => State::Down,
                (true, false) => State::Degraded,
            },
            state: incident.state.label(),
            started: Moment::new(incident.started_at),
            duration: duration(incident.duration_seconds),
            notes,
            earlier,
        }
    }
}

/// The published page, once for each of [`PERIODS`].
pub fn show(
    report: &Report,
    look: &Look,
    pictures: &[Picture],
    links: &Links,
    indexable: bool,
) -> laravel::Result<Rendered> {
    let style = style(look);
    let frame = Frame::new(look, pictures, style.as_deref(), Some(links), indexable);
    // Without bars nothing on the page belongs to a period.
    let periods = if look.show_bars { &PERIODS[..] } else { &PERIODS[..1] };
    Ok(Rendered {
        html: periods
            .iter()
            .map(|ago| page(report, &frame, *ago))
            .collect::<laravel::Result<_>>()?,
        style,
    })
}

/// The page as the panel's form has it now.
pub fn preview(report: &Report, look: &Look, pictures: &[Picture]) -> laravel::Result<String> {
    let style = style(look);
    page(
        report,
        &Frame::new(look, pictures, style.as_deref(), None, false),
        PERIODS[0],
    )
}

fn page(report: &Report, frame: &Frame<'_>, ago: i64) -> laravel::Result<String> {
    let one_site = report.sites.len() == 1;
    let (open, over): (Vec<_>, Vec<_>) = report.incidents.iter().partition(|one| one.ended_at.is_none());
    let recent = report.updated_at.minus((RECENT_DAYS * 24).hours());
    Ok(view(
        "status.show",
        data! {
            frame,
            name => &report.name,
            headline => &report.headline,
            sentence => sentence(report),
            state => report.state,
            updated => Moment::new(report.updated_at),
            now => ago == 0,
            period => Period::new(ago, report.updated_at.in_tz("UTC")?.date()),
            groups => groups(report, ago)?,
            open => open.into_iter().map(|one| IncidentView::new(one, one_site)).collect::<Vec<_>>(),
            recent => over
                .into_iter()
                .filter(|one| one.ended_at.is_some_and(|ended| ended >= recent))
                .map(|one| IncidentView::new(one, one_site))
                .collect::<Vec<_>>(),
        },
    )
    .render()?
    .into_string())
}

/// What a visitor notices, in one plain sentence.
fn sentence(report: &Report) -> String {
    let now: Vec<(&str, State)> = report
        .sites
        .iter()
        .map(|site| (site.name.as_str(), site.state))
        .collect();
    let names = affected(&now, report.state);
    let about = match (report.state, names.as_slice()) {
        (_, []) => return "The state shows here as soon as the page has a site.".to_owned(),
        (State::Operational, [_]) => return "The site answered its last check, and no incident is open.".to_owned(),
        (State::Operational, _) => return "Every site answered its last check, and no incident is open.".to_owned(),
        (_, [first, second, third]) => format!("{first}, {second} and {third}."),
        (_, [first, second, third, more @ ..]) => {
            format!("{first}, {second}, {third} and {} more.", more.len())
        }
        (State::Degraded, _) => told(report).unwrap_or_else(|| "You may meet slow pages or errors there.".to_owned()),
        (State::Down, _) => since(report),
        (State::NoData, _) => "The last checks are missing, so the state is not known.".to_owned(),
    };
    let rest_works = now.len() > names.len()
        && now
            .iter()
            .all(|(_, state)| *state == report.state || *state == State::Operational);
    if rest_works {
        format!("{about} All other sites work.")
    } else {
        about
    }
}

/// The newest open incident that a member wrote about one of the sites with problems.
fn told(report: &Report) -> Option<String> {
    let title = report
        .incidents
        .iter()
        .find(|one| {
            one.ended_at.is_none()
                && !one.automatic
                && report
                    .sites
                    .iter()
                    .any(|site| site.site_id == one.site_id && site.state == report.state)
        })?
        .title
        .trim();
    Some(if title.ends_with(['.', '!', '?']) {
        title.to_owned()
    } else {
        format!("{title}.")
    })
}

fn since(report: &Report) -> String {
    let mut starts: Vec<String> = report
        .sites
        .iter()
        .filter(|site| site.state == State::Down)
        .filter_map(|site| {
            report
                .incidents
                .iter()
                .find(|one| one.ended_at.is_none() && one.automatic && one.site_id == site.site_id)
        })
        .map(|one| {
            let same_day = one.started_at.strftime("%F").to_string() == report.updated_at.strftime("%F").to_string();
            let clock = if same_day { "%H:%M" } else { "%-d %b, %H:%M" };
            one.started_at.strftime(clock).to_string()
        })
        .collect();
    starts.dedup();
    match starts.as_slice() {
        [start] => format!("Not reachable since {start} UTC."),
        _ => "Not reachable right now.".to_owned(),
    }
}

/// The days of a period, oldest first.
fn window(days: &[Day], ago: i64) -> &[Day] {
    let end = days.len().saturating_sub(ago as usize);
    &days[end.saturating_sub(PERIOD_DAYS as usize)..end]
}

fn groups(report: &Report, ago: i64) -> laravel::Result<Vec<GroupView<'_>>> {
    let small = report.sites.len() <= OPEN_UP_TO;
    report
        .sites
        .chunk_by(|one, next| one.group == next.group)
        .map(|sites| {
            let state = worst(sites.iter().map(|site| site.state));
            let days = (0..PERIOD_DAYS as usize)
                .map(|day| {
                    worst(
                        sites
                            .iter()
                            .filter_map(|site| window(&site.days, ago).get(day))
                            .map(|day| day.state)
                            // A site that is newer than the day says nothing about it.
                            .filter(|state| *state != State::NoData),
                    )
                })
                .collect();
            Ok(GroupView {
                name: sites[0].group.as_deref(),
                count: match sites.len() {
                    1 => "1 site".to_owned(),
                    many => format!("{many} sites"),
                },
                open: small || state != State::Operational,
                state,
                state_label: state.label(),
                days,
                sites: sites
                    .iter()
                    .map(|site| site_view(site, &report.incidents, ago))
                    .collect::<laravel::Result<_>>()?,
            })
        })
        .collect()
}

fn worst(states: impl Iterator<Item = State>) -> State {
    let states: Vec<(&str, State)> = states.map(|state| ("", state)).collect();
    status_report::overall(&states)
}

fn site_view<'a>(site: &'a SiteReport, incidents: &[IncidentReport], ago: i64) -> laravel::Result<SiteView<'a>> {
    let days = window(&site.days, ago);
    let words = |day: &Day| {
        let date = day.date.strftime("%-d %b %Y");
        match day.percent {
            Some(value) => format!("{date}: {}, {}", day.state.label(), percent(value)),
            None => format!("{date}: {}", day.state.label()),
        }
    };
    let trouble: Vec<String> = days
        .iter()
        .filter(|day| matches!(day.state, State::Degraded | State::Down))
        .map(words)
        .collect();
    let checked = days.iter().any(|day| day.checks > 0);
    let (checks, passed) = days.iter().fold((0, 0), |(checks, passed), day| {
        (checks + day.checks, passed + day.passed)
    });
    Ok(SiteView {
        name: &site.name,
        domain: site.domain.as_deref(),
        state: site.state,
        state_label: site.state.label(),
        uptime: status_report::percent(passed, checks).map(percent),
        summary: match (checked, trouble.is_empty()) {
            (false, _) => "No data on these days.".to_owned(),
            (true, true) => "No trouble on any day.".to_owned(),
            (true, false) => format!("{}. No trouble on the other days.", trouble.join(". ")),
        },
        days: days
            .iter()
            .map(|day| {
                let start = day.date.to_zoned_datetime(TimeZone::UTC)?.timestamp();
                let end = start.plus(24.hours());
                let happened = incidents
                    .iter()
                    .filter(|one| one.site_id == site.site_id && one.started_at < end)
                    .filter(|one| one.ended_at.is_none_or(|ended| ended >= start))
                    .take(3)
                    .map(|one| format!("\n{}, {}", one.title, duration(one.duration_seconds)));
                Ok(DayView {
                    state: day.state,
                    label: std::iter::once(words(day)).chain(happened).collect(),
                })
            })
            .collect::<laravel::Result<_>>()?,
    })
}

#[derive(Serialize)]
struct Month<'a> {
    name: String,
    count: String,
    incidents: Vec<IncidentView<'a>>,
}

/// Every incident that is kept, the newest month first. `incidents` holds one more than fits when
/// there are more.
pub fn history(
    page: &StatusPage,
    mut incidents: Vec<IncidentReport>,
    sites: usize,
    look: &Look,
    pictures: &[Picture],
    links: &Links,
) -> laravel::Result<String> {
    let more = incidents.len() > HISTORY_SHOWN;
    incidents.truncate(HISTORY_SHOWN);
    incidents.sort_by_key(|one| std::cmp::Reverse(one.started_at));
    let month = |one: &IncidentReport| one.started_at.strftime("%B %Y").to_string();
    let months: Vec<Month> = incidents
        .chunk_by(|one, next| month(one) == month(next))
        .map(|of_month| Month {
            name: month(&of_month[0]),
            count: match of_month.len() {
                1 => "1 incident".to_owned(),
                many => format!("{many} incidents"),
            },
            incidents: of_month.iter().map(|one| IncidentView::new(one, sites == 1)).collect(),
        })
        .collect();
    let style = style(look);
    Ok(view(
        "status.history",
        data! {
            frame => Frame::new(look, pictures, style.as_deref(), Some(links), page.indexable),
            name => &page.name,
            days => INCIDENT_DAYS,
            shown => more.then_some(HISTORY_SHOWN),
            months,
        },
    )
    .render()?
    .into_string())
}

/// "99.98%", and a plain "100%".
fn percent(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}%")
    } else {
        format!("{value:.2}%")
    }
}

pub fn badge(report: &Report) -> laravel::Result<String> {
    let label = report.state.label().to_lowercase();
    // Verdana at 11px is close to 6.6px a letter, and textLength makes it exact.
    let text = label.len() * 66 / 10;
    Ok(view(
        "status.badge",
        data! { state => report.state, label, text, value_width => text + 26, width => text + 26 + 48 },
    )
    .render()?
    .into_string())
}
