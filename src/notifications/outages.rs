//! The sites, servers and database programs a team was told are down, from the first alert to the message that they are
//! back, and who said "I am on it".

use std::time::Duration;

use laravel::auth::{Access, policy};
use laravel::db;
use laravel::model::{BelongsTo, model, update};
use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp, ToSpan};
use sokmo_engine::database::DatabaseKind;

use crate::actions::incidents::silent_since;
use crate::models::{Server, Site, TeamRole, User, team_access};
use crate::notifications::{OutageEscalation, events};

/// How long an outage stays in the table after it ended. The daily summary looks back seven days.
const KEPT_DAYS: i64 = 30;

/// So many good checks in a row end an outage. One is not enough: what goes up and down would send "down" and
/// "back" again and again.
const GOOD_CHECKS: i32 = 3;

/// Checks that come closer together count as one, such as that of a deploy beside that of the minute.
const APART_SECONDS: i64 = 30;

/// An outage whose last failed check is older says nothing about this moment: the panel was off, or its
/// checks are paused by a deploy. Sites are checked every minute, unreachable servers every five.
pub(super) fn quiet_since(moment: Timestamp, of_site: bool) -> Timestamp {
    if of_site {
        silent_since(moment)
    } else {
        moment.minus(10.minutes())
    }
}

/// One site, server or database program that is or was down. Exactly one of `site_id` and `server_id` is
/// set, and with a server `database_kind` says which of its programs it is about.
#[model(route_key = "public_id")]
pub struct Outage {
    pub id: u64,
    #[default]
    pub public_id: Uuid,
    pub team_id: u64,
    pub site_id: Option<u64>,
    pub server_id: Option<u64>,
    pub database_kind: Option<String>,
    /// When the checks began to fail. `created_at` is when the team was told.
    pub started_at: Timestamp,
    /// The first failed check after the last time without checks.
    pub seen_again_at: Option<Timestamp>,
    pub last_failed_at: Timestamp,
    /// First answer since the last failure, even if checking paused before recovery was confirmed.
    pub first_answer_at: Option<Timestamp>,
    /// The first of the good checks in a row since then. The outage is still open: it has to stay well first.
    pub answers_since: Option<Timestamp>,
    /// The last of them that counts.
    pub answered_at: Option<Timestamp>,
    #[default]
    pub good_checks: i32,
    /// How often it went away in this outage.
    #[default]
    pub times: i32,
    /// The first good check after which it stayed well.
    pub ended_at: Option<Timestamp>,
    pub reacted_at: Option<Timestamp>,
    pub reacted_by_id: Option<u64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Option<Site>>,
    #[belongs_to]
    pub server: BelongsTo<Option<Server>>,
    #[belongs_to]
    pub reacted_by: BelongsTo<Option<User>>,
}

impl Outage {
    /// Whether a check that was asked at `asked` counts after the one of `last`. Take `now` while the row is locked:
    /// a `last` after it is from before the clock was set back, and must not keep the checks out until then.
    pub fn accepts_check(last: Option<Timestamp>, asked: Timestamp, now: Timestamp) -> bool {
        last.is_none_or(|last| asked >= last || last > now)
    }

    /// The last good check, when the next one at `now` still belongs to the same row.
    fn last_good(&self, now: Timestamp) -> Option<Timestamp> {
        self.answered_at
            .filter(|last| *last >= silent_since(now) && *last <= now)
    }

    /// When it began to answer, whether it is sure yet that it stays or not.
    pub(super) fn over_since(&self) -> Option<Timestamp> {
        self.ended_at.or(self.answers_since)
    }

    /// It answered at the last check, and since then nobody checked for a while.
    pub fn unchecked(&self) -> bool {
        self.answered_at
            .is_some_and(|last| last < silent_since(laravel::now().timestamp()))
    }

    /// How long the checks saw it down, up to `end`, and whether that is all: nobody knows about a time
    /// without checks.
    pub(super) fn lasted(&self, end: Timestamp) -> (Duration, bool) {
        let (since, until) = self.seen(end);
        let lasted = until.duration_since(since).unsigned_abs();
        (lasted, until == end && self.seen_again_at.is_none())
    }

    /// Its last run of failed checks, up to `end`.
    pub(super) fn seen(&self, end: Timestamp) -> (Timestamp, Timestamp) {
        // It answered before `end`, and then nobody checked for a while.
        let gap = self.first_answer_at.or(self.answers_since).is_some_and(|at| at < end);
        let goes_on = !gap && self.last_failed_at >= quiet_since(end, self.site_id.is_some());
        let until = if goes_on { end } else { self.last_failed_at };
        (self.seen_again_at.unwrap_or(self.started_at), until)
    }

    /// The same in words, such as "4 minutes or more, with a time without checks".
    pub(super) fn length(&self, end: Timestamp) -> String {
        let (lasted, whole) = self.lasted(end);
        let gap = if whole {
            ""
        } else {
            " or more, with a period without checks"
        };
        format!("{}{gap}", events::minutes(lasted))
    }

    pub fn open_for_team(team_id: u64) -> db::Builder<Self> {
        Self::query().filter(Self::team_id.eq(team_id) & Self::ended_at.is_null())
    }

    /// The program that it is about, when it is not the whole server.
    pub fn database(&self) -> Option<DatabaseKind> {
        self.database_kind.as_deref().and_then(DatabaseKind::from_key)
    }

    /// The site's or server's name, or "MySQL on db-1". Load both relations first.
    pub fn name(&self) -> String {
        match (self.site.as_ref(), self.server.as_ref(), self.database()) {
            (Some(site), _, _) => site.name.clone(),
            (None, Some(server), Some(kind)) => format!("{} on {}", kind.name(), server.name),
            (None, Some(server), None) => server.name.clone(),
            (None, None, _) => String::new(),
        }
    }

    /// Its page in the panel. Load both relations first.
    pub fn path(&self) -> String {
        match (self.site.as_ref(), self.server.as_ref()) {
            (Some(site), _) => format!("/sites/{}", site.public_id),
            (None, Some(server)) => format!("/servers/{}", server.public_id),
            (None, None) => "/notifications".to_owned(),
        }
    }

    /// Records that `user` looks into it. The first person wins: `false` when it is over or taken.
    pub async fn react(&self, user: &User) -> laravel::Result<bool> {
        let taken = update!(Self::query()
            .filter(Self::id.eq(self.id) & Self::ended_at.is_null() & Self::reacted_at.is_null()) {
            reacted_at: laravel::now(),
            reacted_by_id: Some(user.id),
        })
        .await?;
        Ok(taken == 1)
    }

    /// Takes the reaction back, so the escalation counts again.
    pub async fn withdraw(&self) -> laravel::Result<bool> {
        let changed = update!(Self::query()
            .filter(Self::id.eq(self.id) & Self::ended_at.is_null() & Self::reacted_at.is_not_null()) {
            reacted_at: None::<Timestamp>,
            reacted_by_id: None::<u64>,
        })
        .await?;
        Ok(changed == 1)
    }
}

pub(crate) enum Subject<'a> {
    Site(&'a Site),
    Server(&'a Server),
    Database(&'a Server, DatabaseKind),
}

impl Subject<'_> {
    fn ids(&self) -> (Option<i64>, Option<i64>, Option<&'static str>) {
        match self {
            Self::Site(site) => (Some(signed(site.id)), None, None),
            Self::Server(server) => (None, Some(signed(server.id)), None),
            Self::Database(server, kind) => (None, Some(signed(server.id)), Some(kind.key())),
        }
    }

    fn team_id(&self) -> i64 {
        signed(match self {
            Self::Site(site) => site.team_id,
            Self::Server(server) | Self::Database(server, _) => server.team_id,
        })
    }
}

/// The open outage of this subject. In a transaction, two checks of it come one after the other.
fn open(subject: &Subject<'_>) -> db::Builder<Outage> {
    let open = Outage::query().filter(Outage::ended_at.is_null()).lock_for_update();
    match subject {
        Subject::Site(site) => open.filter(Outage::site_id.eq(site.id)),
        Subject::Server(server) => open.filter(Outage::server_id.eq(server.id) & Outage::database_kind.is_null()),
        Subject::Database(server, kind) => {
            open.filter(Outage::server_id.eq(server.id) & Outage::database_kind.eq(kind.key()))
        }
    }
}

/// Notes a failed check of something the team was told is down. Opens the outage the first time. After good checks
/// that were not enough, it goes on. Says whether nobody checked for a while before this run of failed checks.
/// Call it in a transaction, with the state that belongs to it.
pub(crate) async fn failed(subject: Subject<'_>, since: Timestamp, now: Timestamp) -> laravel::Result<bool> {
    let (site_id, server_id, database_kind) = subject.ids();
    if let Some(mut outage) = open(&subject).first().await? {
        let quiet = |moment| quiet_since(moment, site_id.is_some());
        let last_check = outage.answered_at.unwrap_or(outage.last_failed_at);
        let unseen = last_check < quiet(now)
            || outage.last_failed_at < since
            // That time ended with a good check.
            || outage.answers_since.is_some_and(|good| outage.last_failed_at < quiet(good));
        let times = outage.times + i32::from(outage.answers_since.is_some());
        update!(outage {
            last_failed_at: now,
            seen_again_at: if unseen { Some(now) } else { outage.seen_again_at },
            times,
            first_answer_at: None::<Timestamp>,
            answers_since: None::<Timestamp>,
            answered_at: None::<Timestamp>,
            good_checks: 0,
        })
        .await?;
        return Ok(unseen);
    }
    let team_id = subject.team_id();
    let told = laravel::now().timestamp();
    // Another worker may have opened it since: the partial unique index keeps one.
    db::query!(
        "INSERT INTO outages (team_id, site_id, server_id, database_kind, started_at, last_failed_at, created_at, updated_at)
         VALUES ({team_id}, {site_id}, {server_id}, {database_kind}, {since}, {now}, {told}, {told})
         ON CONFLICT DO NOTHING"
    )
    .insert()
    .await?;
    Ok(false)
}

/// An outage that is over, for the message about it.
pub(crate) struct Ended {
    pub outage: Outage,
    /// When it began to answer for good.
    pub at: Timestamp,
    /// The channels that were told nobody reacted: they must hear the end too.
    pub told: Vec<u64>,
}

impl Ended {
    /// How long it lasted, in words.
    pub fn length(&self) -> String {
        self.outage.length(self.at)
    }
}

/// What a good check says about the outage.
pub(crate) enum Answered {
    /// It has to stay well a little longer.
    NotYet,
    /// It stayed well, and the outage is closed.
    Over(Box<Ended>),
    /// No outage is open.
    Nothing,
}

/// Notes a good check of something the team was told is down. The third in a row closes the outage, which then ended
/// with the first of them. A longer time without checks is no good check, so they are counted from the start again.
/// Call it in a transaction, with the state that it changes and the message.
pub(crate) async fn answered(subject: Subject<'_>, now: Timestamp) -> laravel::Result<Answered> {
    let Some(mut outage) = open(&subject).first().await? else {
        return Ok(Answered::Nothing);
    };
    match outage.last_good(now) {
        Some(last) if last > now.minus(APART_SECONDS.seconds()) => return Ok(Answered::NotYet),
        Some(_) => {
            let good_checks = outage.good_checks.saturating_add(1);
            update!(outage {
                good_checks,
                answered_at: Some(now),
            })
            .await?;
        }
        None => {
            let first = outage.first_answer_at.or(outage.answers_since).unwrap_or(now);
            update!(outage {
                good_checks: 1,
                first_answer_at: Some(first),
                answers_since: Some(now),
                answered_at: Some(now),
            })
            .await?;
        }
    }
    if outage.good_checks < GOOD_CHECKS {
        return Ok(Answered::NotYet);
    }
    Ok(Answered::Over(Box::new(close(outage, now).await?)))
}

/// Closes the outage at once, whatever the checks say. Call it in a transaction.
pub(crate) async fn ended(subject: Subject<'_>, now: Timestamp) -> laravel::Result<Option<Ended>> {
    match open(&subject).first().await? {
        Some(outage) => Ok(Some(close(outage, now).await?)),
        None => Ok(None),
    }
}

async fn close(mut outage: Outage, now: Timestamp) -> laravel::Result<Ended> {
    let at = outage.last_good(now).and(outage.answers_since).unwrap_or(now);
    update!(outage {
        ended_at: Some(at),
        answered_at: Some(now),
    })
    .await?;
    let told = OutageEscalation::query()
        .filter(OutageEscalation::outage_id.eq(outage.id))
        .pluck(OutageEscalation::channel_id)
        .await?;
    Ok(Ended { outage, at, told })
}

pub async fn prune_outages() -> laravel::Result<()> {
    Outage::query()
        .filter(Outage::ended_at.lt(laravel::now().minus(KEPT_DAYS.days())))
        .delete()
        .await?;
    Ok(())
}

fn signed(id: u64) -> i64 {
    i64::try_from(id).unwrap_or(i64::MAX)
}

pub struct OutagePolicy;

#[policy]
impl OutagePolicy {
    /// Who may deploy may also say "I am on it".
    pub async fn react(user: &User, outage: &Outage) -> laravel::Result<Access> {
        team_access(user, outage.team_id, TeamRole::can_deploy).await
    }
}
