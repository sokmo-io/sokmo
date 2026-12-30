//! The email that an email channel gets: the same words as every other channel, and for some messages a picture.

use http::StatusCode;
use laravel::mail::{Attachment, Mailable, Message as Email};
use laravel::time::Timestamp;
use laravel::time::tz::TimeZone;
use laravel::view::view;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

use crate::notifications::transport::plain_text;
use crate::notifications::{Channel, Delivery, EventType, Message, Severity, panel_url};

const GOOD: &str = "#2bb5a0";
const QUIET: &str = "#c3e6df";
const BAD: &str = "#e5484d";
const WARNING: &str = "#d08a18";
/// Nobody checked.
const UNKNOWN: &str = "#b4bac4";

/// How many parts the line of one day has.
const PARTS: i64 = 24;

/// What an email draws beside the words. Other channels do not send it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Picture {
    Outage(OutagePicture),
    Day(DayPicture),
}

/// The checks before a site was called down, and what happened around the first that failed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OutagePicture {
    pub site: String,
    /// "shop.example.com answers 502 Bad Gateway."
    pub line: String,
    pub since: Timestamp,
    /// Oldest first.
    pub checks: Vec<Check>,
    pub steps: Vec<Step>,
    /// How long after a deploy it began, such as "2 minutes".
    pub after_deploy: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub at: Timestamp,
    pub passed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub at: Timestamp,
    pub bad: bool,
    pub title: String,
    pub text: Option<String>,
}

/// One day of a team.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DayPicture {
    pub title: String,
    pub since: Timestamp,
    pub now: Timestamp,
    pub line: Option<String>,
    /// What was down in this time, each with its outages.
    pub rows: Vec<Row>,
    pub more_rows: usize,
    pub needs: Vec<Need>,
    pub more_needs: usize,
    pub also: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub name: String,
    pub down: Vec<(Timestamp, Timestamp)>,
    /// When nobody checked, between two failed checks.
    pub unknown: Vec<(Timestamp, Timestamp)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Need {
    pub name: String,
    pub what: String,
    pub bad: bool,
}

/// "502 Bad Gateway".
pub(super) fn status(code: i32) -> String {
    let reason = u16::try_from(code)
        .ok()
        .and_then(|code| StatusCode::from_u16(code).ok())
        .and_then(|code| code.canonical_reason());
    match reason {
        Some(reason) => format!("{code} {reason}"),
        None => code.to_string(),
    }
}

pub struct AlertEmail {
    pub subject: String,
    /// For programs that show no HTML.
    pub text: String,
    view: &'static str,
    data: Value,
}

impl AlertEmail {
    pub(super) fn new(channel: &Channel, team: &str, delivery: &Delivery) -> Self {
        let message = &*delivery.message;
        let zone = channel.zone();
        let mut data = json!({
            "subject": message.title,
            "team": team,
            "channel": channel.name,
            "settings": panel_url("/notifications"),
            "button": message.url.as_deref().map(|url| json!({ "text": button(url), "url": url })),
            "lines": message.text.split('\n').collect::<Vec<_>>(),
            "facts": message.facts.iter().filter(|fact| !fact.data_only).collect::<Vec<_>>(),
            "title": message.title,
            "outage": null,
            "daily": null,
        });
        let view = match &message.picture {
            Some(Picture::Day(day)) => {
                add(&mut data, day_of(day, &zone));
                data["daily"] = json!(channel.digest_at.map(|at| at.strftime("%H:%M").to_string()));
                "mail.summary"
            }
            Some(Picture::Outage(outage)) => {
                data["color"] = json!(color(Severity::Danger));
                data["label"] = json!(format!(
                    "Down since {}",
                    when(outage.since, laravel::now().timestamp(), &zone)
                ));
                data["lines"] = json!([outage.line]);
                if let Some(button) = data["button"].as_object_mut() {
                    button.insert("text".to_owned(), json!(format!("Open {}", outage.site)));
                }
                data["outage"] = outage_of(outage, message.url.as_deref(), &zone);
                "mail.alert"
            }
            None => {
                data["color"] = json!(color(message.severity));
                let label = match delivery.event.known() {
                    Some(EventType::Test) => "Test",
                    Some(EventType::DeploySucceeded | EventType::ProvisionSucceeded) => "Done",
                    // Several things that went well, and not all of them were wrong before.
                    Some(EventType::QuietHours) if message.severity == Severity::Success => "Update",
                    _ => label(message.severity),
                };
                let at = when(delivery.created_at, laravel::now().timestamp(), &zone);
                data["label"] = json!(format!("{label}, {at}"));
                "mail.alert"
            }
        };
        Self {
            subject: message.title.clone(),
            text: words(message, &zone),
            view,
            data,
        }
    }
}

impl Mailable for AlertEmail {
    fn build(&self) -> laravel::Result<Email> {
        Ok(framed(self.view, &self.data).subject(&self.subject).text(&self.text))
    }
}

/// An email in the frame of `resources/views/mail/layout.html`. The mark is a part of the email, so opening it
/// asks no server for anything.
pub(crate) fn framed(name: &str, values: &Value) -> Email {
    let mark = include_bytes!("../../resources/images/mail-mark.png");
    Email::new()
        .view(view(name, values))
        .embed("mark", Attachment::from_bytes(mark.as_slice(), "sokmo.png"))
}

/// The same as text: the words of the other channels, and what the picture adds.
fn words(message: &Message, zone: &TimeZone) -> String {
    let mut more = Vec::new();
    match &message.picture {
        Some(Picture::Outage(outage)) => {
            let now = laravel::now().timestamp();
            more.push(outage.line.clone());
            more.extend(outage.steps.iter().map(|step| {
                let text = step.text.as_ref().map(|text| format!(". {text}")).unwrap_or_default();
                format!("{} {}{text}", when(step.at, now, zone), step.title)
            }));
            if let (Some(after), Some(releases)) = (&outage.after_deploy, releases(outage, message.url.as_deref())) {
                more.push(format!(
                    "It began {after} after a deploy. Releases you can roll back to: {releases}"
                ));
            }
        }
        Some(Picture::Day(day)) => {
            more.extend(day.line.clone());
            more.extend(day.needs.iter().map(|need| format!("{}: {}", need.name, need.what)));
            more.extend(and_more(day.more_needs));
            more.extend(day.also.clone());
        }
        None => {}
    }
    let text = plain_text(message);
    if more.is_empty() {
        text
    } else {
        format!("{text}\n\n{}", more.join("\n"))
    }
}

fn and_more(count: usize) -> Option<String> {
    (count > 0).then(|| format!("And {count} more."))
}

fn add(data: &mut Value, more: Value) {
    if let (Some(data), Value::Object(more)) = (data.as_object_mut(), more) {
        data.extend(more);
    }
}

fn label(severity: Severity) -> &'static str {
    match severity {
        Severity::Danger => "Problem",
        Severity::Warning => "Needs a look",
        Severity::Success => "Resolved",
        Severity::Info => "Update",
    }
}

/// Dark enough for words on white, and light enough on black.
fn color(severity: Severity) -> &'static str {
    match severity {
        Severity::Danger => "#d9363e",
        Severity::Warning => "#b26a00",
        Severity::Success => "#04806f",
        Severity::Info => "#667085",
    }
}

fn button(url: &str) -> &'static str {
    let path = Url::parse(url).map(|url| url.path().to_owned()).unwrap_or_default();
    match path.split('/').nth(1).unwrap_or_default() {
        "" => "Open the overview",
        "sites" => "Open the site",
        "servers" => "Open the server",
        "deployments" => "Open the deploy",
        "backups" => "Open Backups",
        "notifications" => "Open Notifications",
        _ => "Open in Sokmo",
    }
}

/// "14:32", with the day when `now` is on another one.
fn when(at: Timestamp, now: Timestamp, zone: &TimeZone) -> String {
    let (at, now) = (at.to_zoned_datetime(zone.clone()), now.to_zoned_datetime(zone.clone()));
    if at.date() == now.date() {
        at.strftime("%H:%M").to_string()
    } else {
        at.strftime("%H:%M on %-d %B").to_string()
    }
}

/// The way back, when a deploy may be the reason.
fn releases(outage: &OutagePicture, site: Option<&str>) -> Option<String> {
    outage
        .after_deploy
        .as_ref()
        .and(site)
        .map(|site| format!("{site}?tab=deployments"))
}

fn outage_of(outage: &OutagePicture, url: Option<&str>, zone: &TimeZone) -> Value {
    let clock = |at: Timestamp| at.to_zoned_datetime(zone.clone()).strftime("%H:%M").to_string();
    let paint = |good: bool| if good { GOOD } else { BAD };
    json!({
        "bars": outage.checks.iter().map(|check| paint(check.passed)).collect::<Vec<_>>(),
        "from": outage.checks.first().map(|check| clock(check.at)),
        "to": outage.checks.last().map(|check| clock(check.at)),
        "steps": outage.steps.iter().map(|step| json!({
            "at": clock(step.at),
            "color": paint(!step.bad),
            "title": step.title,
            "text": step.text,
        })).collect::<Vec<_>>(),
        "after": outage.after_deploy,
        "back": releases(outage, url),
    })
}

fn day_of(day: &DayPicture, zone: &TimeZone) -> Value {
    let (since, now) = (day.since.as_millisecond(), day.now.as_millisecond());
    let part = |row: &Row, index: i64| {
        let from = since + (now - since) * index / PARTS;
        let to = since + (now - since) * (index + 1) / PARTS;
        // The check that ends an outage found it well, so its moment does not count.
        let within = |times: &[(Timestamp, Timestamp)]| {
            times.iter().any(|(began, over)| {
                let (began, over) = (began.as_millisecond(), over.as_millisecond());
                began < to && (over > from || began >= from)
            })
        };
        if within(&row.down) {
            BAD
        } else if within(&row.unknown) {
            UNKNOWN
        } else {
            QUIET
        }
    };
    let bars = |row: &Row| (0..PARTS).map(|index| part(row, index)).collect::<Vec<_>>();
    let rows: Vec<_> = day.rows.iter().map(|row| (&row.name, bars(row))).collect();
    let has_gap = rows.iter().any(|(_, bars)| bars.contains(&UNKNOWN));
    json!({
        "title": day.title,
        "day": day.now.to_zoned_datetime(zone.clone()).strftime("%A, %-d %B").to_string(),
        "line": day.line,
        "rows": rows.iter().map(|(name, bars)| json!({ "name": name, "bars": bars })).collect::<Vec<_>>(),
        "more_rows": and_more(day.more_rows),
        "gap": has_gap,
        "from": when(day.since, day.now, zone),
        "needs": day.needs.iter().map(|need| json!({
            "name": need.name,
            "what": need.what,
            "color": if need.bad { BAD } else { WARNING },
        })).collect::<Vec<_>>(),
        "more": and_more(day.more_needs),
        "also": day.also,
    })
}
