//! Turning the minute-by-minute `/up` checks into incidents: one alert when a site has failed
//! enough checks in a row, and one message when it answers again and stayed well.

use laravel::db;
use laravel::model::{BelongsTo, create, model, update};
use laravel::time::{Dates, Timestamp, ToSpan};

use crate::actions::domain_way::Told;
use crate::actions::incidents::silent_since;
use crate::actions::server_changes::{self, Near};
use crate::actions::what_changed::{ChangeKind, WhatChanged};
use crate::actions::{database_answers, server_alerts};
use crate::models::{HealthCheck, Site};
use crate::notifications::email::status;
use crate::notifications::events::{NEAR_MINUTES, minutes};
use crate::notifications::{
    Answered, Check, NotificationSettings, OutagePicture, Picture, SeenOutage, Step, Subject, notify, notify_with,
    outage_answered, outage_failed, site_down, site_recovered,
};
use crate::support::writes::once;

/// How many checks the email draws.
const DRAWN_CHECKS: u64 = 30;

/// A site's run of failed checks, and whether the team has been told it is down.
#[model(table = "site_monitors")]
pub struct SiteMonitor {
    pub id: u64,
    pub site_id: u64,
    #[default]
    pub consecutive_failures: i32,
    /// When the current run of failed checks began. Once the team was told, a good check in between does not end it.
    pub failing_since: Option<Timestamp>,
    /// Set when the team was told the site is down; cleared when it answers again and stayed well.
    pub down_since: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Site>,
}

/// Records one check of `site` (`status_code` 0 means no answer) and sends the down or recovered
/// message when the check starts or ends an incident. A site that fails because its server is down
/// stays quiet: the server's own alert covers it. So does one whose database program stopped. Each write is conditional, so a second
/// check of the same answer never sends the same message twice. The state is saved with its message
/// or not at all, so the next check tries both again. Errors are logged, not returned: the
/// remaining sites still get checked.
pub async fn observe(site: &Site, status_code: i32) {
    observe_way(site, status_code, None).await;
}

/// The same. `way` is what keeps visitors from the server, for the message.
pub async fn observe_way(site: &Site, status_code: i32, way: Option<&Told>) {
    if let Err(error) = record(site, status_code, way).await {
        tracing::error!(%error, site.id = site.id, "could not record the site's incident state");
    }
}

/// Whether one more failed check tells the team that the site is down.
pub async fn tells_next(site_id: u64) -> laravel::Result<bool> {
    let monitor = SiteMonitor::first_where(SiteMonitor::site_id.eq(site_id)).await?;
    let (failures, told) = monitor.map_or((0, false), |monitor| {
        (monitor.consecutive_failures, monitor.down_since.is_some())
    });
    Ok(!told && failures.saturating_add(1) >= threshold())
}

fn threshold() -> i32 {
    let threshold = NotificationSettings::current().down_after_checks.max(1);
    i32::try_from(threshold).unwrap_or(i32::MAX)
}

async fn record(site: &Site, status_code: i32, way: Option<&Told>) -> laravel::Result<()> {
    let monitor = match SiteMonitor::first_where(SiteMonitor::site_id.eq(site.id)).await? {
        Some(monitor) => monitor,
        None => once(create!(SiteMonitor { site_id: site.id })).await?,
    };
    let this_site = SiteMonitor::query().filter(SiteMonitor::site_id.eq(site.id));
    let now = laravel::now().timestamp();
    if monitor.down_since.is_some() {
        return Box::pin(told(site, status_code)).await;
    }
    // Each check that says something about it updates the row. Nobody knows how the site was in a longer time
    // without one.
    let failing = monitor.consecutive_failures > 0;
    let unseen = failing && monitor.updated_at < silent_since(now);

    if status_code == 200 {
        if failing {
            update!(this_site {
                consecutive_failures: 0,
                failing_since: None::<Timestamp>,
            })
            .await?;
        }
        return Ok(());
    }

    let failing_since = match monitor.failing_since {
        Some(since) if failing && !unseen => {
            once(update!(this_site.clone() { consecutive_failures += 1 })).await?;
            since
        }
        _ => {
            once(update!(this_site.clone() {
                consecutive_failures: 1,
                failing_since: now,
            }))
            .await?;
            server_alerts::check_soon(site).await?;
            now
        }
    };

    let threshold = threshold();
    let failures = if unseen {
        1
    } else {
        monitor.consecutive_failures.saturating_add(1)
    };
    if failures < threshold {
        return Ok(());
    }
    if server_alerts::explains(site, failing_since).await? {
        return Box::pin(server_alerts::site_stays_quiet(site)).await;
    }
    if database_answers::explained(std::slice::from_ref(site))
        .await?
        .contains(&site.id)
    {
        return Ok(());
    }
    // An error here must not cost the alert.
    let near = match way {
        // A change on the server does not lead visitors away from it.
        Some(_) => Near::Nothing,
        None => server_changes::near(site, failing_since)
            .await
            .inspect_err(|error| tracing::warn!(%error, site.id = site.id, "could not read what changed on the server"))
            .unwrap_or(Near::Nothing),
    };
    match near {
        Near::Wait => return Ok(()),
        Near::Change(change) => match Box::pin(server_changes::tell_sites(&change, site)).await {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(error) => {
                tracing::error!(%error, site.id = site.id, "could not send one message for the server's sites")
            }
        },
        Near::Nothing => {}
    }
    // The alert goes out without it when it cannot be read.
    let changed = WhatChanged::before(site, failing_since)
        .await
        .inspect_err(|error| tracing::warn!(%error, site.id = site.id, "could not read what changed on the site"))
        .ok();
    let picture = Box::pin(outage_picture(
        site,
        failing_since,
        failures,
        status_code,
        changed.as_ref(),
    ))
    .await
    .inspect_err(|error| tracing::warn!(%error, site.id = site.id, "could not read the checks for the email"))
    .ok();
    db::transaction(async |_| {
        keep(site).await?;
        let opened = update!(this_site
            .filter(SiteMonitor::down_since.is_null())
            .filter(SiteMonitor::consecutive_failures.ge(threshold)) {
            down_since: laravel::now(),
        })
        .await?;
        if opened == 1 {
            outage_failed(Subject::Site(site), failing_since).await?;
            let failures = u32::try_from(failures).unwrap_or(u32::MAX);
            let mut notice = site_down(site, failures, status_code, changed.as_ref(), way);
            // The picture shows what happened before. The way says more, and it is the first thing to read.
            notice.message.picture = picture.filter(|_| way.is_none());
            Box::pin(notify(notice)).await?;
        }
        Ok(())
    })
    .await
}

/// One check of a site that the team was told is down. The count of the site and its outage are saved together.
async fn told(site: &Site, status_code: i32) -> laravel::Result<()> {
    let unseen = db::transaction(async |_| {
        // Another check can have ended the outage since. Then the next failed one begins from the start.
        let Some(monitor) = told_down(site).await? else {
            return Ok(false);
        };
        if status_code == 200 {
            Box::pin(answers(site, monitor)).await?;
            return Ok(false);
        }
        Box::pin(fails(site, &monitor)).await
    })
    .await?;
    if unseen {
        server_alerts::check_soon(site).await?;
    }
    Ok(())
}

/// Says whether nobody checked for a while before this run of failed checks.
async fn fails(site: &Site, monitor: &SiteMonitor) -> laravel::Result<bool> {
    let now = laravel::now().timestamp();
    let since = monitor.failing_since.unwrap_or(now);
    let unseen = outage_failed(Subject::Site(site), since).await? || monitor.updated_at < silent_since(now);
    let failures = monitor.consecutive_failures.saturating_add(1);
    update!(SiteMonitor::query().filter(SiteMonitor::id.eq(monitor.id)) {
        consecutive_failures: if unseen { 1 } else { failures },
        failing_since: Some(if unseen { now } else { since }),
    })
    .await?;
    Ok(unseen)
}

/// A failed check that was stored after the good ones before this, and whose worker died before it came here. After a
/// time without checks the good ones are counted from the start anyway.
async fn missed_failure(monitor: &SiteMonitor) -> laravel::Result<bool> {
    let answered = monitor.consecutive_failures == 0;
    if !answered || monitor.updated_at < silent_since(laravel::now().timestamp()) {
        return Ok(false);
    }
    HealthCheck::query()
        .filter(HealthCheck::site_id.eq(monitor.site_id) & HealthCheck::checked_at.gt(monitor.updated_at))
        .filter(HealthCheck::status_code.ne(200))
        .exists()
        .await
}

/// The site answers after the team was told that it is down. Only when it has stayed well, the team hears that too.
async fn answers(site: &Site, mut monitor: SiteMonitor) -> laravel::Result<()> {
    if missed_failure(&monitor).await? {
        fails(site, &monitor).await?;
        monitor = SiteMonitor::find_or_fail(monitor.id).await?;
    }
    let this_site = SiteMonitor::query().filter(SiteMonitor::id.eq(monitor.id));
    let (at, last_failed_at, times, told) = match outage_answered(Subject::Site(site)).await? {
        Answered::NotYet => {
            update!(this_site {
                consecutive_failures: 0
            })
            .await?;
            return Ok(());
        }
        Answered::Over(ended) => (ended.at, ended.outage.last_failed_at, ended.outage.times, ended.told),
        Answered::Nothing => (laravel::now().timestamp(), monitor.updated_at, 1, Vec::new()),
    };
    update!(this_site {
        consecutive_failures: 0,
        failing_since: None::<Timestamp>,
        down_since: None::<Timestamp>,
    })
    .await?;
    let since = monitor.failing_since.or(monitor.down_since);
    let outage = SeenOutage {
        lasted: since.map(|since| at.duration_since(since).unsigned_abs()),
        answers_since: at,
        seen_until: (last_failed_at < silent_since(at)).then_some(last_failed_at),
        // A new run of failures began after the alert, so there was a time without checks.
        before: monitor.down_since < monitor.failing_since,
        times,
    };
    Box::pin(notify_with(site_recovered(site, &outage), &told)).await?;
    Ok(())
}

/// The monitor of a site that the team was told is down. Two checks at once come one after the other here.
async fn told_down(site: &Site) -> laravel::Result<Option<SiteMonitor>> {
    keep(site).await?;
    SiteMonitor::query()
        .filter(SiteMonitor::site_id.eq(site.id) & SiteMonitor::down_since.is_not_null())
        .lock_for_update()
        .first()
        .await
}

/// The last checks and what happened around the first that failed, for the email.
async fn outage_picture(
    site: &Site,
    since: Timestamp,
    failures: i32,
    status_code: i32,
    changed: Option<&WhatChanged>,
) -> laravel::Result<Picture> {
    let mut checks = HealthCheck::query()
        .filter(HealthCheck::site_id.eq(site.id))
        .order_by(HealthCheck::checked_at.desc())
        .order_by(HealthCheck::id.desc())
        .limit(DRAWN_CHECKS)
        .get()
        .await?;
    // The monitor notes its time right after the check. An old check may be gone, and then the email says no answer
    // instead of a wrong one.
    let first = HealthCheck::query()
        .filter(HealthCheck::site_id.eq(site.id))
        .filter(HealthCheck::checked_at.le(since) & HealthCheck::checked_at.gt(since.minus(1.minute())))
        .order_by(HealthCheck::checked_at.desc())
        .order_by(HealthCheck::id.desc())
        .first()
        .await?
        .filter(|check| check.status_code != 200);
    checks.reverse();
    let change = changed.and_then(|changed| changed.nearest(NEAR_MINUTES));
    // It went live, failed, and the release before it is back.
    let undone = change.is_some_and(|change| change.kind == ChangeKind::Deploy && change.note.is_some());
    let mut steps = Vec::new();
    if let Some(change) = change {
        // "4f2c9ab went live: Fix checkout totals"
        let (title, note) = change
            .what
            .split_once(": ")
            .map_or((change.what.as_str(), None), |(title, note)| (title, Some(note)));
        let text = [change.by.as_deref(), note].into_iter().flatten().collect::<Vec<_>>();
        let text = [(!text.is_empty()).then(|| text.join(": ")), change.note.clone()];
        let text = text.into_iter().flatten().collect::<Vec<_>>();
        steps.push(Step {
            at: change.at,
            bad: undone,
            title: title.to_owned(),
            text: (!text.is_empty()).then(|| text.join(". ")),
        });
    }
    steps.push(Step {
        at: since,
        bad: true,
        title: "First failed check".to_owned(),
        text: first.map(|check| match check.status_code {
            0 => "No answer".to_owned(),
            code => status(code),
        }),
    });
    steps.push(Step {
        at: laravel::now().timestamp(),
        bad: true,
        title: format!("{failures} checks failed in a row"),
        text: Some("Sokmo checks every minute and tells you when it is back.".to_owned()),
    });
    Ok(Picture::Outage(OutagePicture {
        site: site.name.clone(),
        line: match status_code {
            0 => format!("{} does not answer.", site.domain),
            code => format!("{} answers {}.", site.domain, status(code)),
        },
        since,
        checks: checks
            .iter()
            .map(|check| Check {
                at: check.checked_at,
                passed: check.status_code == 200,
            })
            .collect(),
        steps,
        after_deploy: change
            .filter(|change| change.kind == ChangeKind::Deploy && !undone)
            .map(|change| minutes(since.duration_since(change.at).unsigned_abs())),
    }))
}

/// Takes the site before its monitor, as a removal does, so the two cannot wait for each other.
async fn keep(site: &Site) -> laravel::Result<()> {
    let id = i64::try_from(site.id)?;
    db::query!("SELECT id FROM sites WHERE id = {id} FOR KEY SHARE")
        .statement()
        .await?;
    Ok(())
}
