//! The incidents status pages show: found by the checks, or opened by a member.
//!
//! They follow what visitors met, so a site counts as down here also when its server is the cause and
//! the team got the server's alert instead.

use laravel::db;
use laravel::model::create;
use laravel::prelude::*;
use laravel::time::{Dates, Timestamp};
use laravel::validation::invalid;

use crate::models::{AuditLog, HealthCheck, IncidentNote, IncidentState, PULSE_LENGTH, Site, SiteIncident, User};
use crate::notifications::NotificationSettings;

/// Checks run every minute. After this long without one, nobody knows how the site was.
pub const SILENCE_MINUTES: i64 = 5;

/// Older incidents left every status page.
pub const INCIDENT_DAYS: i64 = 90;

impl SiteIncident {
    /// When it ended. An automatic incident whose checks stopped ended with its last failed check:
    /// the time after that is unknown.
    pub fn ended_by(&self, now: Timestamp) -> Option<Timestamp> {
        self.ended_at.or_else(|| {
            self.last_failed_at
                .filter(|last| self.automatic && *last < silent_since(now))
        })
    }
}

/// The last moment a check may be from to still say something about now.
pub fn silent_since(now: Timestamp) -> Timestamp {
    now.minus(SILENCE_MINUTES.minutes())
}

/// Takes one check of a site into its automatic incident. An error is logged: the check itself is
/// stored, and the next one comes in a minute.
pub async fn observe(site_id: u64, status_code: i32) {
    if let Err(error) = record(site_id, status_code).await {
        tracing::error!(%error, site.id = site_id, "could not record the site's incident");
    }
}

async fn record(site_id: u64, status_code: i32) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    let silent = silent_since(now);
    let id = i64::try_from(site_id)?;

    if status_code == 200 {
        db::query!(
            "UPDATE site_incidents
             SET ended_at = CASE WHEN last_failed_at < {silent} THEN last_failed_at ELSE {now} END, updated_at = {now}
             WHERE site_id = {id} AND automatic AND ended_at IS NULL"
        )
        .statement()
        .await?;
        return Ok(());
    }

    let continued = db::query!(
        "UPDATE site_incidents SET last_failed_at = {now}, updated_at = {now}
         WHERE site_id = {id} AND automatic AND ended_at IS NULL AND last_failed_at >= {silent}"
    )
    .update()
    .await?;
    if continued > 0 {
        return Ok(());
    }

    db::query!(
        "UPDATE site_incidents SET ended_at = last_failed_at, updated_at = {now}
         WHERE site_id = {id} AND automatic AND ended_at IS NULL"
    )
    .statement()
    .await?;

    let checks: Vec<(i32, Timestamp)> = HealthCheck::query()
        .filter(HealthCheck::site_id.eq(site_id))
        .order_by(HealthCheck::id.desc())
        .limit(PULSE_LENGTH)
        .get()
        .await?
        .into_iter()
        .map(|check| (check.status_code, check.checked_at))
        .collect();
    let (failures, since) = failing_run(&checks, now);
    if failures < NotificationSettings::current().down_after_checks.max(1) {
        return Ok(());
    }
    db::query!(
        "INSERT INTO site_incidents (site_id, automatic, started_at, last_failed_at, created_at, updated_at)
         VALUES ({id}, true, {since}, {now}, {now}, {now})
         ON CONFLICT DO NOTHING"
    )
    .statement()
    .await?;
    Ok(())
}

/// How many of the newest checks failed in a row without a silence between them, and when the first
/// of them ran.
fn failing_run(newest_first: &[(i32, Timestamp)], now: Timestamp) -> (u32, Timestamp) {
    let mut run = (0, now);
    for &(status_code, checked_at) in newest_first {
        if status_code == 200 || checked_at < silent_since(run.1) {
            break;
        }
        run = (run.0 + 1, checked_at);
    }
    run
}

/// Opens an incident by hand, for trouble the checks do not see.
pub async fn open(
    user: &User,
    site: &Site,
    title: &str,
    state: IncidentState,
    body: &str,
) -> laravel::Result<SiteIncident> {
    if state == IncidentState::Resolved {
        invalid!(state => "Choose another state. A new incident is not resolved yet.");
    }
    Box::pin(db::transaction(async |_| {
        let incident = create!(SiteIncident {
            site_id: site.id,
            title: title,
            started_at: laravel::now(),
        })
        .await?;
        write_note(user, &incident, state, body).await?;
        diary(user, site.id, "incident.open").await?;
        Ok(incident)
    }))
    .await
}

/// One each quarter of an hour, for a whole day.
pub const MOST_NOTES: u64 = 100;

/// Adds a note. `Resolved` closes an incident a member opened; one from the checks closes by itself.
pub async fn add_note(user: &User, incident: &SiteIncident, state: IncidentState, body: &str) -> laravel::Result<()> {
    Box::pin(db::transaction(async |_| {
        let mut incident = locked(incident).await?;
        let now = laravel::now().timestamp();
        let resolved = state == IncidentState::Resolved;
        let ended = incident.ended_by(now).is_some();
        if ended && !resolved {
            invalid!(state => "This incident has ended. Choose Resolved, or open a new incident.");
        }
        if resolved && !ended && incident.automatic {
            invalid!(state => "The checks still fail. This incident closes by itself when the site answers again.");
        }
        let closes = resolved && !ended;
        // It can always be closed.
        let notes = IncidentNote::query().filter(IncidentNote::incident_id.eq(incident.id));
        if !closes && notes.count().await? >= MOST_NOTES {
            invalid!(body => "This incident has {MOST_NOTES} notes, and that is the most. Edit the last one instead.");
        }
        write_note(user, &incident, state, body).await?;
        if closes {
            laravel::model::update!(incident { ended_at: now }).await?;
        }
        diary(
            user,
            incident.site_id,
            if closes { "incident.close" } else { "incident.note" },
        )
        .await
    }))
    .await
}

/// Corrects the words of a note. Its state and time stay: they are the history of the incident.
pub async fn edit_note(user: &User, incident: &SiteIncident, note: IncidentNote, body: &str) -> laravel::Result<()> {
    let mut note = note;
    Box::pin(db::transaction(async |_| {
        laravel::model::update!(note { body }).await?;
        diary(user, incident.site_id, "incident.note.edit").await
    }))
    .await
}

pub async fn rename(user: &User, incident: &SiteIncident, title: &str) -> laravel::Result<()> {
    Box::pin(db::transaction(async |_| {
        let mut incident = by_hand(incident).await?;
        laravel::model::update!(incident { title: title }).await?;
        diary(user, incident.site_id, "incident.edit").await
    }))
    .await
}

pub async fn delete(user: &User, incident: &SiteIncident) -> laravel::Result<()> {
    Box::pin(db::transaction(async |_| {
        let incident = by_hand(incident).await?;
        let site_id = incident.site_id;
        incident.delete().await?;
        diary(user, site_id, "incident.delete").await
    }))
    .await
}

async fn locked(incident: &SiteIncident) -> laravel::Result<SiteIncident> {
    SiteIncident::query()
        .filter(SiteIncident::id.eq(incident.id))
        .lock_for_update()
        .first_or_fail()
        .await
}

/// What the checks recorded is a fact, so only an incident a member opened can be renamed or deleted.
async fn by_hand(incident: &SiteIncident) -> laravel::Result<SiteIncident> {
    let incident = locked(incident).await?;
    if incident.automatic {
        invalid!(incident => "Sokmo’s checks recorded this incident. Add a note to explain it.");
    }
    Ok(incident)
}

async fn write_note(user: &User, incident: &SiteIncident, state: IncidentState, body: &str) -> laravel::Result<()> {
    create!(IncidentNote {
        incident_id: incident.id,
        state,
        body: body,
        author_name: &user.name,
    })
    .await?;
    Ok(())
}

async fn diary(user: &User, site_id: u64, action: &str) -> laravel::Result<()> {
    let domain = Site::query()
        .filter(Site::id.eq(site_id))
        .value(Site::domain)
        .await?
        .unwrap_or_default();
    AuditLog::user(user, action, &domain, "succeeded", None).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::failing_run;
    use laravel::time::Timestamp;

    fn at(minute: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + minute * 60).expect("a valid time")
    }

    #[test]
    fn a_failing_run_ends_at_a_success_or_a_silence() {
        let now = at(20);
        assert_eq!(
            failing_run(&[(0, at(20)), (502, at(19)), (200, at(18)), (0, at(17))], now),
            (2, at(19))
        );
        assert_eq!(failing_run(&[(0, at(20)), (0, at(19)), (0, at(9))], now), (2, at(19)));
        assert_eq!(failing_run(&[(200, at(20))], now), (0, now));
    }
}
