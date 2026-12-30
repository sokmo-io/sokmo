//! Turning the minute-by-minute `/up` checks into incidents: one alert when a site has failed
//! enough checks in a row, and one message when it answers again and stayed well.

use laravel::db;
use laravel::model::{BelongsTo, model, update};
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
    Answered, Check, NotificationSettings, Outage, OutagePicture, Picture, SeenOutage, Step, Subject, notify,
    notify_with, outage_answered, outage_failed, site_down, site_recovered,
};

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
    /// When the last check that counted was asked. The good checks of a site that is well are not noted. `None` before
    /// the first one, and in rows from before Sokmo kept it.
    pub checked_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Site>,
}

impl SiteMonitor {
    pub(crate) fn last_check(&self) -> Timestamp {
        self.checked_at.unwrap_or(self.updated_at)
    }
}

/// Records one check of `site` (`status_code` 0 means no answer) and sends the down or recovered
/// message when the check starts or ends an incident. A site that fails because its server is down
/// stays quiet: the server's own alert covers it. So does one whose database program stopped. Each write is conditional, so a second
/// check of the same answer never sends the same message twice. The state is saved with its message
/// or not at all, so the next check tries both again. Errors are logged, not returned: the
/// remaining sites still get checked.
pub async fn observe(site: &Site, status_code: i32) {
    observe_way(site, status_code, None, laravel::now().timestamp()).await;
}

/// The same. `way` is what keeps visitors from the server, for the message.
pub async fn observe_way(site: &Site, status_code: i32, way: Option<&Told>, asked: Timestamp) {
    if let Err(error) = record(site, status_code, way, asked).await {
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

async fn record(site: &Site, status_code: i32, way: Option<&Told>, asked: Timestamp) -> laravel::Result<()> {
    // Nearly every check: the site answers, and did before. That leaves nothing to count or to lock.
    if status_code == 200 && was_well(site.id).await? {
        return Ok(());
    }
    let (check_server, alert) = db::transaction(async |_| {
        keep(site).await?;
        let mut monitor = locked(site.id, asked).await?;
        if !Outage::accepts_check(monitor.checked_at, asked, laravel::now().timestamp()) {
            return Ok((false, None));
        }
        if monitor.down_since.is_some() {
            if status_code == 200 {
                Box::pin(answers(site, monitor, asked)).await?;
                return Ok((false, None));
            }
            let unseen = Box::pin(fails(site, &mut monitor, asked)).await?;
            return Ok((unseen, None));
        }
        let since = monitor
            .failing_since
            .filter(|_| monitor.consecutive_failures > 0 && monitor.last_check() >= silent_since(asked));
        let failures = match (status_code, since) {
            (200, _) => 0,
            (_, None) => 1,
            _ => monitor.consecutive_failures.saturating_add(1),
        };
        let failing_since = (failures > 0).then_some(since.unwrap_or(asked));
        update!(monitor {
            checked_at: asked,
            consecutive_failures: failures,
            failing_since,
        })
        .await?;
        let alert = failing_since
            .filter(|_| failures >= threshold())
            .map(|at| (at, failures));
        Ok((failures == 1, alert))
    })
    .await?;
    // Server checks and grouped alerts take other locks before the monitor.
    if check_server {
        server_alerts::check_soon(site).await?;
    }
    let Some((failing_since, failures)) = alert else {
        return Ok(());
    };
    Box::pin(tell(site, status_code, way, asked, failing_since, failures)).await
}

/// Whether its last check passed, and the team was not told that it is down.
async fn was_well(site_id: u64) -> laravel::Result<bool> {
    SiteMonitor::query()
        .filter(SiteMonitor::site_id.eq(site_id) & SiteMonitor::consecutive_failures.eq(0))
        .filter(SiteMonitor::down_since.is_null())
        .exists()
        .await
}

async fn locked(site_id: u64, asked: Timestamp) -> laravel::Result<SiteMonitor> {
    let row = SiteMonitor::query()
        .filter(SiteMonitor::site_id.eq(site_id))
        .lock_for_update();
    if let Some(monitor) = row.clone().first().await? {
        return Ok(monitor);
    }
    let id = i64::try_from(site_id)?;
    db::query!(
        "INSERT INTO site_monitors (site_id, created_at, updated_at) VALUES ({id}, {asked}, {asked})
         ON CONFLICT DO NOTHING"
    )
    .insert()
    .await?;
    row.first_or_fail().await
}

async fn tell(
    site: &Site,
    status_code: i32,
    way: Option<&Told>,
    asked: Timestamp,
    failing_since: Timestamp,
    failures: i32,
) -> laravel::Result<()> {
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
        let opened = update!(SiteMonitor::query()
            .filter(SiteMonitor::site_id.eq(site.id) & SiteMonitor::down_since.is_null())
            .filter(SiteMonitor::consecutive_failures.ge(threshold())) {
            down_since: laravel::now(),
        })
        .await?;
        if opened == 1 {
            outage_failed(Subject::Site(site), failing_since, asked).await?;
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

/// Says whether nobody checked for a while before this run of failed checks.
async fn fails(site: &Site, monitor: &mut SiteMonitor, asked: Timestamp) -> laravel::Result<bool> {
    let since = monitor.failing_since.unwrap_or(asked);
    let unseen = outage_failed(Subject::Site(site), since, asked).await? || monitor.last_check() < silent_since(asked);
    let failures = monitor.consecutive_failures.saturating_add(1);
    update!(monitor {
        checked_at: asked,
        consecutive_failures: if unseen { 1 } else { failures },
        failing_since: Some(if unseen { asked } else { since }),
    })
    .await?;
    Ok(unseen)
}

/// A worker can stop after saving a failure and before breaking the run of good answers.
async fn missed_failure(monitor: &SiteMonitor, asked: Timestamp) -> laravel::Result<Option<Timestamp>> {
    if monitor.consecutive_failures != 0 {
        return Ok(None);
    }
    let last = monitor.last_check();
    HealthCheck::query()
        .filter(HealthCheck::site_id.eq(monitor.site_id) & HealthCheck::status_code.ne(200))
        .filter(HealthCheck::checked_at.gt(last) & HealthCheck::checked_at.le(asked))
        .order_by(HealthCheck::checked_at.desc())
        .value(HealthCheck::checked_at)
        .await
}

/// The site answers after the team was told that it is down. Only when it has stayed well, the team hears that too.
async fn answers(site: &Site, mut monitor: SiteMonitor, asked: Timestamp) -> laravel::Result<()> {
    if let Some(failed) = missed_failure(&monitor, asked).await? {
        fails(site, &mut monitor, failed).await?;
    }
    let this_site = SiteMonitor::query().filter(SiteMonitor::id.eq(monitor.id));
    let (at, last_failed_at, times, told) = match outage_answered(Subject::Site(site), asked).await? {
        Answered::NotYet => {
            update!(this_site {
                checked_at: asked,
                consecutive_failures: 0
            })
            .await?;
            return Ok(());
        }
        Answered::Over(ended) => (ended.at, ended.outage.last_failed_at, ended.outage.times, ended.told),
        Answered::Nothing => (asked, monitor.last_check(), 1, Vec::new()),
    };
    update!(this_site {
        checked_at: asked,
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
    // Before checks carried their own time the monitor noted it right after the check.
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
