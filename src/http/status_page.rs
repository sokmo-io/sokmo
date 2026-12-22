//! The public side of a status page: its HTML, JSON and badge, all made from one [`Report`] and kept
//! in memory for a short time, so many visitors cost one build.

use laravel::cache::{self, LockTimeout};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::actions::status_pages;
use crate::actions::status_report::{Progress, Report, State, duration};
use crate::models::StatusPage;

/// How old a public page can be, in seconds. Browsers and proxies keep it as long.
pub const FRESH_SECONDS: i64 = 20;

#[derive(Clone, Serialize, Deserialize)]
pub struct Published {
    pub html: String,
    pub json: String,
    pub badge: String,
    pub indexable: bool,
}

fn key(slug: &str) -> String {
    format!("status-page:{slug}")
}

/// The published page at `slug`, or `None` for one that is unknown or not published.
pub async fn published(slug: &str) -> laravel::Result<Option<Published>> {
    // The default store can be the database; this one asks nobody.
    let store = cache::store("memory")?;
    let key = key(slug);
    if let Some(page) = store.get::<Published>(&key).await? {
        return Ok(Some(page));
    }
    let Some(found) = StatusPage::first_where(StatusPage::slug.eq(slug) & StatusPage::published.eq(true)).await? else {
        return Ok(None);
    };

    // One visitor builds; the others wait for it.
    let built = store
        .lock(&format!("{key}:build"), 10.seconds())
        .block(5.seconds())
        .get(async || {
            if let Some(page) = store.get::<Published>(&key).await? {
                return Ok(page);
            }
            let page = build(&found).await?;
            store.put(&key, &page, FRESH_SECONDS.seconds()).await?;
            Ok(page)
        })
        .await;
    match built {
        Ok(page) => Ok(Some(page)),
        Err(error) if error.is::<LockTimeout>() => Err(laravel::abort(503).with_header("retry-after", "10")),
        Err(error) => Err(error),
    }
}

async fn build(page: &StatusPage) -> laravel::Result<Published> {
    let listed = status_pages::listed_on(&[page.id])
        .await?
        .remove(&page.id)
        .unwrap_or_default();
    let report = Report::build(&page.name, &listed).await?;
    Ok(Published {
        html: render(&report, Some(&page.slug), page.indexable)?,
        json: serde_json::to_string(&report)?,
        badge: badge(&report)?,
        indexable: page.indexable,
    })
}

/// After a change in the panel, so the public page does not lag behind it.
pub async fn forget(slug: &str) -> laravel::Result<()> {
    cache::store("memory")?.forget(&key(slug)).await?;
    Ok(())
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
struct NoteView<'a> {
    state: &'static str,
    text: &'a str,
    at: Moment,
}

#[derive(Serialize)]
struct IncidentView<'a> {
    /// Only when the title does not name it already.
    site: Option<&'a str>,
    title: &'a str,
    ongoing: bool,
    state: &'static str,
    started: Moment,
    duration: String,
    notes: Vec<NoteView<'a>>,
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

/// The page's HTML. Without a `slug` it is a preview in the panel, which has no address yet.
pub fn render(report: &Report, slug: Option<&str>, indexable: bool) -> laravel::Result<String> {
    let sites: Vec<SiteView> = report
        .sites
        .iter()
        .map(|site| {
            let count = |state: State| site.days.iter().filter(|day| day.state == state).count();
            let uptime = site.uptime_percent.map(percent);
            SiteView {
                name: &site.name,
                domain: site.domain.as_deref(),
                state: site.state,
                state_label: site.state.label(),
                summary: format!(
                    "Uptime by day: {} operational, {} degraded, {} down, {} without data",
                    count(State::Operational),
                    count(State::Degraded),
                    count(State::Down),
                    count(State::NoData),
                ),
                uptime,
                days: site
                    .days
                    .iter()
                    .map(|day| DayView {
                        state: day.state,
                        label: match day.percent {
                            Some(value) => format!(
                                "{}: {}, {}",
                                day.date.strftime("%-d %b %Y"),
                                day.state.label(),
                                percent(value)
                            ),
                            None => format!("{}: No data", day.date.strftime("%-d %b %Y")),
                        },
                    })
                    .collect(),
            }
        })
        .collect();
    let incidents: Vec<IncidentView> = report
        .incidents
        .iter()
        .map(|incident| IncidentView {
            site: Some(incident.site.as_str()).filter(|site| report.sites.len() > 1 && !incident.title.contains(site)),
            title: &incident.title,
            ongoing: incident.ended_at.is_none(),
            state: incident.state.label(),
            started: Moment::new(incident.started_at),
            duration: duration(incident.duration_seconds),
            notes: incident
                .notes
                .iter()
                .rev()
                .map(|note| NoteView {
                    state: Progress::from(note.state).label(),
                    text: &note.text,
                    at: Moment::new(note.at),
                })
                .collect(),
        })
        .collect();

    Ok(view(
        "status.show",
        data! {
            name => &report.name,
            headline => &report.headline,
            state => report.state,
            updated => Moment::new(report.updated_at),
            sites,
            incidents,
            slug,
            indexable,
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

fn badge(report: &Report) -> laravel::Result<String> {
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
