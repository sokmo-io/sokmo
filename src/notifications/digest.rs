//! One message a day about how things stand, at the time the channel's owner picked.

use std::collections::HashSet;

use laravel::db;
use laravel::model::update;
use laravel::time::{Dates, Timestamp, ToSpan, ZonedDateTime};

use crate::models::{Server, Site, SiteIncident};
use crate::notifications::outages::Outage;
use crate::notifications::{
    Channel, ChannelKind, ChannelRules, DayPicture, EventType, Fact, Message, Need, Picture, Row, Severity, deliver,
    panel_url, truncate,
};
use crate::support::counted;

use sokmo_engine::database::DatabaseKind;

/// How far back a summary looks when the last one is longer ago, because the panel was off.
const LONGEST_DAYS: i64 = 7;
/// How many names one line lists.
const LISTED: usize = 8;
/// How many lines the email draws or lists.
const DRAWN: usize = 6;

/// Runs every minute. After the panel was off for days, a channel gets one summary, not one per day.
pub async fn send_digests() -> laravel::Result<()> {
    let due = Channel::known()
        .filter(Channel::digest_at.is_not_null() & Channel::next_digest_at.le(laravel::now()))
        .order_by(Channel::id)
        .get()
        .await?;
    for channel in &due {
        if let Err(error) = Box::pin(send(channel)).await {
            tracing::error!(%error, channel.id = channel.id, "could not send the daily summary");
        }
    }
    Ok(())
}

async fn send(channel: &Channel) -> laravel::Result<()> {
    let now = laravel::now();
    let next = ChannelRules::of(channel).next_digest(&now)?;
    db::transaction(async |_| {
        // Moving the time on is the claim: a second worker no longer finds this one.
        let claimed = update!(Channel::query()
            .filter(Channel::id.eq(channel.id) & Channel::next_digest_at.eq(channel.next_digest_at)) {
            next_digest_at: next,
            last_digest_at: Some(now.timestamp()),
        })
        .await?;
        if claimed == 1 {
            let message = digest(channel, &now).await?;
            deliver(channel, EventType::DailyDigest, &message).await?;
        }
        Ok(())
    })
    .await
}

#[derive(Default, db::FromRow)]
struct Deploys {
    done: i64,
    failed: i64,
}

async fn digest(channel: &Channel, now: &ZonedDateTime) -> laravel::Result<Message> {
    let oldest = now.minus(LONGEST_DAYS.days()).timestamp();
    let since = channel
        .last_digest_at
        .unwrap_or_else(|| now.minus(1.day()).timestamp())
        .max(oldest);
    let now = now.timestamp();

    let outages = Outage::query()
        .filter(Outage::site_id.is_null() | Outage::site_id.is_in(Site::work_ids()))
        .filter(Outage::team_id.eq(channel.team_id))
        // What answered again before the last summary was in that one, also when it was not sure yet.
        .filter(db::raw!(
            "(COALESCE(first_answer_at, answers_since, ended_at) > {since}
             OR ended_at IS NULL AND answers_since IS NULL)"
        ))
        .with((Outage::site, Outage::server))
        .order_by(Outage::started_at)
        .order_by(Outage::id)
        .get()
        .await?;
    let (down, over) = down_and_over(&outages);
    let lasted = |outage: &&Outage| {
        let end = outage.over_since().unwrap_or(now);
        format!("{} ({})", outage.name(), outage.length(end))
    };

    let team_id = i64::try_from(channel.team_id)?;
    let deploys = db::query!(
        "SELECT COUNT(*) FILTER (WHERE status = 'succeeded') AS done,
            COUNT(*) FILTER (WHERE status IN ('failed', 'rolled_back') AND NOT build_stopped) AS failed
         FROM deployments WHERE team_id = {team_id} AND finished_at > {since} AND finished_at <= {now}"
    )
    .select_one_as::<Deploys>()
    .await?
    .unwrap_or_default();

    let servers = Server::query()
        .filter(Server::team_id.eq(channel.team_id))
        .order_by(Server::name)
        .get()
        .await?;
    let alerts: Vec<_> = servers.iter().filter_map(server_alert).collect();

    // They also hold what the checks of a site saw while its server or database got the alert, or before the team
    // heard of it.
    let incidents: Vec<SiteIncident> = SiteIncident::query()
        .filter(SiteIncident::automatic.eq(true) & SiteIncident::last_failed_at.gt(since))
        .filter(
            SiteIncident::site_id.is_in(
                Site::for_work()
                    .filter(Site::team_id.eq(channel.team_id))
                    .select_column(Site::id),
            ),
        )
        .order_by(SiteIncident::started_at)
        .order_by(SiteIncident::id)
        .get()
        .await?;
    let failing = failing(&incidents, &down, now).await?;

    let left_out = not_checked(channel.team_id).await?;
    let mut facts = Vec::new();
    let mut parts = Vec::new();
    if !down.is_empty() {
        parts.push(format!("{} down now", down.len()));
        facts.push(Fact::new("Down now", list(down.iter().map(lasted))));
    }
    if !failing.is_empty() {
        parts.push(format!("{} failing now", counted(failing.len() as u64, "site")));
        facts.push(Fact::new(
            "Failing now",
            list(failing.iter().map(|(_, name)| name.clone())),
        ));
    }
    if !over.is_empty() {
        parts.push(count(over.len(), "outage"));
        facts.push(Fact::new("Was down", list(over.iter().map(lasted))));
    }
    if !alerts.is_empty() {
        parts.push(count(alerts.len(), "server alert"));
        facts.push(Fact::new(
            "Needs a look",
            list(alerts.iter().map(|(server, what)| format!("{} ({what})", server.name))),
        ));
    }
    if deploys.failed > 0 {
        parts.push(count(usize::try_from(deploys.failed)?, "failed deploy"));
    }
    parts.extend(left_out.iter().map(|(title, _)| title.clone()));
    let trouble = !parts.is_empty();
    if deploys.done > 0 || deploys.failed > 0 {
        facts.push(Fact::new(
            "Deploys",
            format!("{} done, {} failed or rolled back", deploys.done, deploys.failed),
        ));
    }

    // The other channels draw nothing.
    let picture = match channel.kind {
        ChannelKind::Email => {
            let seen = Seen {
                outages: &outages,
                incidents: &incidents,
                failing: &failing,
                alerts: &alerts,
                deploys: &deploys,
                left_out: left_out.as_ref(),
            };
            Some(Picture::Day(day(channel, seen, since, now).await?))
        }
        _ => None,
    };
    let since = since
        .to_zoned_datetime(channel.zone())
        .strftime("%H:%M on %-d %B")
        .to_string();
    // The email says it beside its picture.
    let left_out = left_out.filter(|_| picture.is_none()).map(|(_, text)| text);
    let (title, text) = said(&parts, &since, left_out);
    Ok(Message {
        title: truncate(&format!("Daily summary: {title}"), 250),
        text,
        severity: if !down.is_empty() || !failing.is_empty() {
            Severity::Danger
        } else if trouble {
            Severity::Warning
        } else {
            Severity::Info
        },
        url: Some(panel_url("/")),
        facts,
        picture,
    })
}

fn server_alert(server: &Server) -> Option<(&Server, String)> {
    let mut alerts = server.metric_alerts.open();
    if server.agent_silent() {
        alerts.push(EventType::AgentSilent.label());
    }
    (!alerts.is_empty()).then(|| (server, alerts.join(", ")))
}

fn needs_a_look(server: &Server) -> String {
    let metrics = server.metric_alerts.open();
    let metrics = (!metrics.is_empty()).then(|| format!("{} alert", metrics.join(", ")));
    let agent = server.agent_silent().then(|| EventType::AgentSilent.label().to_owned());
    metrics.into_iter().chain(agent).collect::<Vec<_>>().join(", ")
}

/// What answers again counts as over, also while Sokmo makes sure that it stays: when it does, its end is before
/// this summary, and the next one has nothing to say about it.
fn down_and_over(outages: &[Outage]) -> (Vec<&Outage>, Vec<&Outage>) {
    outages.iter().partition(|outage| outage.over_since().is_none())
}

/// The sites whose checks fail while nobody was told, because Sokmo still looks for the reason. Not when a server or
/// a database is down: that is the reason.
async fn failing(incidents: &[SiteIncident], down: &[&Outage], now: Timestamp) -> laravel::Result<Vec<(u64, String)>> {
    if down.iter().any(|outage| outage.site_id.is_none()) {
        return Ok(Vec::new());
    }
    let told: HashSet<u64> = down.iter().filter_map(|outage| outage.site_id).collect();
    let ids: Vec<u64> = incidents
        .iter()
        .filter(|incident| incident.ended_by(now).is_none() && !told.contains(&incident.site_id))
        .map(|incident| incident.site_id)
        .collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let sites = Site::for_work()
        .filter(Site::id.is_in(ids))
        .order_by(Site::name)
        .get()
        .await?;
    Ok(sites.into_iter().map(|site| (site.id, site.name)).collect())
}

/// The title and the text, from the parts that need a look.
fn said(parts: &[String], since: &str, left_out: Option<String>) -> (String, String) {
    let (title, text) = if parts.is_empty() {
        // A quiet day still gets its line: silence would look the same as a broken channel or panel.
        ("no problems".to_owned(), format!("No problems since {since}."))
    } else {
        (parts.join(", "), format!("What happened since {since}."))
    };
    match left_out {
        Some(left_out) => (title, format!("{text} {left_out}")),
        None => (title, text),
    }
}

/// The title's part and the sentence about sites that nobody checks, or "No problems" would speak for them too.
async fn not_checked(team_id: u64) -> laravel::Result<Option<(String, String)>> {
    let sites = Site::query()
        .filter(Site::team_id.eq(team_id) & !Site::known_runtime())
        .count()
        .await?;
    let (were, them) = match sites {
        0 => return Ok(None),
        1 => ("was", "it"),
        _ => ("were", "them"),
    };
    let sites = counted(sites, "site");
    Ok(Some((
        format!("{sites} not checked"),
        format!(
            "{sites} {were} not checked, because a newer version of Sokmo set {them} up. Update Sokmo to check {them} again."
        ),
    )))
}

/// What the summary found in its time.
struct Seen<'a> {
    outages: &'a [Outage],
    incidents: &'a [SiteIncident],
    failing: &'a [(u64, String)],
    alerts: &'a [(&'a Server, String)],
    deploys: &'a Deploys,
    left_out: Option<&'a (String, String)>,
}

/// The same day for the email: what was down as lines, and what needs somebody.
async fn day(channel: &Channel, seen: Seen<'_>, since: Timestamp, now: Timestamp) -> laravel::Result<DayPicture> {
    let Seen {
        outages,
        incidents,
        failing,
        alerts,
        deploys,
        left_out,
    } = seen;
    // Those that are down now stand first.
    let (down, over) = down_and_over(outages);
    // Only the lines that are drawn are worked out: a large team can have thousands of outages.
    let mut drawn: Vec<(About, Row)> = Vec::new();
    let mut known: HashSet<About> = HashSet::new();
    for outage in down.iter().chain(&over) {
        let about = About::outage(outage);
        if known.insert(about) && drawn.len() < DRAWN {
            drawn.push((
                about,
                Row {
                    name: outage.name(),
                    down: Vec::new(),
                    unknown: Vec::new(),
                },
            ));
        }
    }
    for (id, name) in failing {
        if known.insert(About::Site(*id)) && drawn.len() < DRAWN {
            drawn.push((
                About::Site(*id),
                Row {
                    name: name.clone(),
                    down: Vec::new(),
                    unknown: Vec::new(),
                },
            ));
        }
    }
    let more_rows = known.len() - drawn.len();
    for (about, row) in &mut drawn {
        let its_outages: Vec<&&Outage> = down
            .iter()
            .chain(&over)
            .filter(|outage| About::outage(outage) == *about)
            .collect();
        for outage in &its_outages {
            let end = outage.over_since().unwrap_or(now);
            let (began, seen) = outage.seen(end);
            row.down.push((began, seen));
            if began > outage.started_at {
                row.down.push((outage.started_at, outage.started_at));
                row.unknown.push((outage.started_at, began));
            }
            if seen < end {
                row.unknown.push((seen, end));
            }
        }
        let About::Site(id) = *about else { continue };
        let is_failing = failing.iter().any(|(site, _)| *site == id);
        // From the outages' first start to their last end, so each incident is looked at once.
        let from = its_outages.iter().map(|outage| outage.started_at).min();
        let until = its_outages
            .iter()
            .map(|outage| outage.over_since().unwrap_or(now))
            .max();
        row.down.extend(
            incidents
                .iter()
                .filter(|incident| incident.site_id == id)
                .filter_map(|incident| {
                    let last = incident.ended_at.or(incident.last_failed_at)?;
                    let belongs = is_failing
                        || from.is_some_and(|from| last >= from)
                            && until.is_some_and(|until| incident.started_at <= until);
                    belongs.then_some((incident.started_at, last))
                }),
        );
    }
    let mut rows = drawn;

    let mut needs: Vec<(About, Need)> = Vec::new();
    for outage in &down {
        needs.push((
            About::outage(outage),
            Need {
                name: outage.name(),
                what: format!("Down for {}", outage.length(now)),
                bad: true,
            },
        ));
    }
    for (id, name) in failing {
        needs.push((
            About::Site(*id),
            Need {
                name: name.clone(),
                what: "Its health check is failing".to_owned(),
                bad: true,
            },
        ));
    }
    for (server, _) in alerts {
        needs.push((
            About::Server(server.id),
            Need {
                name: server.name.clone(),
                what: needs_a_look(server),
                bad: false,
            },
        ));
    }
    if deploys.failed > 0 {
        let team_id = i64::try_from(channel.team_id)?;
        let failed = db::query!(
            "SELECT sites.id, sites.name, COUNT(*) FROM deployments JOIN sites ON sites.id = deployments.site_id
             WHERE deployments.team_id = {team_id} AND deployments.finished_at > {since} AND deployments.finished_at <= {now}
                AND deployments.status IN ('failed', 'rolled_back') AND NOT deployments.build_stopped
             GROUP BY sites.id, sites.name ORDER BY sites.name"
        )
        .select_as::<(i64, String, i64)>()
        .await?;
        for (id, name, times) in failed {
            let about = About::Site(id.unsigned_abs());
            let what = counted(times.unsigned_abs(), "failed deploy");
            // One line for each site.
            match needs.iter_mut().find(|(other, _)| *other == about) {
                Some((_, need)) => need.what.push_str(&format!(", {what}")),
                None => needs.push((about, Need { name, what, bad: false })),
            }
        }
    }
    // A site and a server may have the same name.
    let sites_named: HashSet<String> = Site::query()
        .filter(Site::team_id.eq(channel.team_id))
        .filter(Site::name.is_in(names_of_servers(&rows, &needs)))
        .pluck(Site::name)
        .await?
        .into_iter()
        .collect();
    let named = |about: About, name: &mut String| {
        if matches!(about, About::Server(_)) && sites_named.contains(name) {
            name.push_str(" (server)");
        }
    };
    rows.iter_mut().for_each(|(about, row)| named(*about, &mut row.name));
    needs.iter_mut().for_each(|(about, need)| named(*about, &mut need.name));

    let quiet = needs.is_empty() && outages.is_empty() && incidents.is_empty();
    let title = match left_out {
        Some((title, _)) if quiet => title.clone(),
        _ => day_title(&needs, quiet),
    };

    let sites = Site::for_work()
        .filter(Site::team_id.eq(channel.team_id))
        .count()
        .await?;
    let own = outages.iter().filter_map(|outage| outage.site_id);
    let troubled: HashSet<u64> = own.chain(incidents.iter().map(|incident| incident.site_id)).collect();
    let left_out = left_out.map(|(_, text)| text.as_str());
    let quiet = needs.is_empty() && outages.is_empty() && left_out.is_none();
    let line = outage_line(troubled.len(), sites, quiet, left_out);

    let team_id = i64::try_from(channel.team_id)?;
    let backups = db::query!(
        "SELECT COUNT(*) FROM backups
         WHERE team_id = {team_id} AND finished_at > {since} AND finished_at <= {now} AND kind = 'database' AND status = 'succeeded'"
    )
    .scalar::<i64>()
    .await?
    .unwrap_or_default();
    let mut also = Vec::new();
    if deploys.done > 0 {
        also.push(format!("{} went live", counted(deploys.done.unsigned_abs(), "deploy")));
    }
    if backups > 0 {
        let were = if backups == 1 { "was" } else { "were" };
        also.push(format!("{} {were} made", counted(backups.unsigned_abs(), "backup")));
    }

    let more_needs = needs.len().saturating_sub(DRAWN);
    Ok(DayPicture {
        title,
        since,
        now,
        line,
        rows: rows.into_iter().map(|(_, row)| row).collect(),
        more_rows,
        needs: needs.into_iter().take(DRAWN).map(|(_, need)| need).collect(),
        more_needs,
        also: (!also.is_empty()).then(|| format!("In the same period, {}.", also.join(" and "))),
    })
}

fn day_title(needs: &[(About, Need)], quiet: bool) -> String {
    let only_sites = needs.iter().all(|(about, _)| matches!(about, About::Site(_)));
    match needs.len() {
        0 if quiet => "No problems".to_owned(),
        0 => "Everything is up again".to_owned(),
        1 if only_sites => "1 site needs a look".to_owned(),
        1 => "1 thing needs a look".to_owned(),
        many if only_sites => format!("{many} sites need a look"),
        many => format!("{many} things need a look"),
    }
}

fn outage_line(troubled: usize, sites: u64, quiet: bool, left_out: Option<&str>) -> Option<String> {
    let line = match troubled {
        0 if sites == 0 && quiet => Some("Everything worked.".to_owned()),
        _ if sites == 0 => None,
        0 if sites == 1 => Some("Your site had no outage.".to_owned()),
        0 => Some(format!("None of your {sites} sites had an outage.")),
        many => Some(format!("{many} of {} had an outage.", counted(sites, "site"))),
    };
    let said = [line.as_deref(), left_out];
    let said: Vec<_> = said.into_iter().flatten().collect();
    (!said.is_empty()).then(|| said.join(" "))
}

/// What a line is about. Two things may have the same name.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum About {
    Site(u64),
    Server(u64),
    Database(u64, Option<DatabaseKind>),
}

impl About {
    fn outage(outage: &Outage) -> Self {
        match (outage.site_id, outage.database_kind.is_some()) {
            (Some(id), _) => Self::Site(id),
            (None, true) => Self::Database(outage.server_id.unwrap_or_default(), outage.database()),
            (None, false) => Self::Server(outage.server_id.unwrap_or_default()),
        }
    }
}

fn names_of_servers(rows: &[(About, Row)], needs: &[(About, Need)]) -> Vec<String> {
    let rows = rows.iter().map(|(about, row)| (about, &row.name));
    let needs = needs.iter().map(|(about, need)| (about, &need.name));
    rows.chain(needs)
        .filter(|(about, _)| matches!(about, About::Server(_)))
        .map(|(_, name)| name.clone())
        .collect()
}

fn list(names: impl ExactSizeIterator<Item = String>) -> String {
    let more = names.len().saturating_sub(LISTED);
    let shown = names.take(LISTED).collect::<Vec<_>>().join(", ");
    if more == 0 {
        shown
    } else {
        format!("{shown} and {more} more")
    }
}

fn count(number: usize, what: &str) -> String {
    format!("{number} {what}{}", if number == 1 { "" } else { "s" })
}
