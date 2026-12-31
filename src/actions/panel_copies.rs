//! The nightly copy of the panel's own database: without it, a lost server takes every connection to every
//! other server with it. See `docs/decisions/0039-a-copy-of-the-panel.md`.
//!
//! The copy holds the secrets of all teams. So it is locked before it leaves the process, never lies on the
//! disk, and has a key that no team has. It counts only after storage gave back what was sent.

use std::pin::pin;
use std::time::Duration;

use laravel::db;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde_json::json;
use sha2::{Digest, Sha256};
use sokmo_engine::job::MAX_PARTS;
use tokio::time::{Instant, sleep, sleep_until, timeout};

use super::backup_plans::{MISSING_AFTER_DAYS, TOLD_EVERY_MINUTES};
use super::{backup_keys, backups, panel_updates, storage};
use crate::jobs::{CopyPanel, TidyPanelCopies};
use crate::models::{
    ActorType, AuditLog, BackupStatus, BackupTrigger, PANEL_COPY_KEEP_DAYS, PANEL_COPY_LOST_MINUTES, PanelCopy,
    PanelCopyPlan, StorageConnection, Team, User,
};
use crate::notifications::{notify, panel_copy_failed, panel_copy_missing, panel_copy_works};
use crate::services::object_storage::{Bucket, Part, StorageError};
use crate::services::panel_dump::{DumpProblem, PanelDumper, Sealer};
use crate::services::public_http::Resolver;
use crate::support::writes::once;

/// The good copies that always stay, however old they are.
const ALWAYS_KEPT: usize = 3;
/// All parts but the last have this size, because some services demand equal ones. 10,000 of them are 78 GB.
const PART_BYTES: usize = 8 * 1024 * 1024;
const PIECE_BYTES: usize = 64 * 1024;
/// Every custom dump begins with this.
const MAGIC: &[u8] = b"PGDMP";
const RETRY_MINUTES: i64 = 10;
/// A worker says this often that it is there.
const ALIVE_EVERY: Duration = Duration::from_secs(30);
/// What storage did not remove is tried again after so long.
const RETRY_HOURS: i64 = 6;
const SWEEP_TIME: Duration = Duration::from_secs(60);

const NO_STORAGE: &str = "Sokmo has no storage for its copy. Choose one on the Backups page.";
const LOST: &str = "The panel stopped while it made the copy.";

/// The one that looks after the panel, made at install.
pub async fn first_team() -> laravel::Result<Team> {
    Team::query().order_by(Team::id).first_or_fail().await
}

/// Locked, so that two clicks do not make two keys.
async fn locked_plan() -> laravel::Result<Option<PanelCopyPlan>> {
    PanelCopyPlan::query().lock_for_update().first().await
}

/// Turns the nightly copy on, or sends it to another storage. The first copy starts at once. Returns whether it
/// waits for one of a newer panel instead.
pub async fn turn_on(user: &User, storage: Option<Uuid>, zone: &str) -> laravel::Result<bool> {
    let team = first_team().await?;
    let first = Box::pin(db::transaction(async |_| {
        Team::query()
            .filter(Team::id.eq(team.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        // Already in the first copy: the backups of the sites are locked with it, maybe before the second one.
        backup_keys::of(&team).await?;
        let connection = chosen(&team, storage).await?;
        storage::check_for_backups(&connection).await?;
        let mut plan = match locked_plan().await? {
            Some(plan) if plan.storage_connection_id == Some(connection.id) => plan,
            Some(mut plan) => {
                update!(plan {
                    storage_connection_id: Some(connection.id),
                    turned_on_at: laravel::now().timestamp(),
                    failing_since: None::<Timestamp>,
                })
                .await?;
                plan
            }
            None => Box::pin(new_plan(user, &connection, zone)).await?,
        };
        AuditLog::for_team(
            user,
            team.id,
            "panel_copy.plan",
            "Sokmo",
            "succeeded",
            Some(json!({ "storage": connection.name })),
        )
        .await?;
        Box::pin(first_in(&mut plan)).await
    }))
    .await?;
    if let First::Queued(id) = first {
        send(id).await;
    }
    Ok(matches!(first, First::Waits))
}

/// What a change of the place brings.
enum First {
    /// The ID of the copy to send.
    Queued(u64),
    /// A copy of a newer panel is in the way. The check of each minute puts one in line when that is over.
    Waits,
    /// There is a new one already, or the one on its way sees to it.
    Nothing,
}

/// Puts a copy in line when there is no new one where they go now. One that waits for the old place goes there
/// instead, at once. One that is on its way to the old place ends first, see [`finish`]. Call it with the plan
/// locked.
async fn first_in(plan: &mut PanelCopyPlan) -> laravel::Result<First> {
    let recent = laravel::now().minus(MISSING_AFTER_DAYS.days()).timestamp();
    let last = last_good(plan).await?;
    let is_new = last.is_some_and(|copy| copy.started_at > Some(recent));
    match PanelCopy::active().lock_for_update().first().await? {
        None if is_new => Ok(First::Nothing),
        None => enqueue(plan, BackupTrigger::Schedule, "The schedule", 1, None)
            .await
            .map(|copy| First::Queued(copy.id)),
        // Its end calls nothing here, so the check of each minute looks for it.
        Some(other) if other.status == BackupStatus::Unknown && !is_new => {
            update!(plan {
                next_run_at: laravel::now()
            })
            .await?;
            Ok(First::Waits)
        }
        Some(waits) if waits.status != BackupStatus::Queued => Ok(First::Nothing),
        Some(waits) if waits.storage_connection_id == plan.storage_connection_id => Ok(First::Nothing),
        Some(mut waits) => {
            update!(waits {
                storage_connection_id: plan.storage_connection_id,
                attempt: 1,
                start_after: None::<Timestamp>,
            })
            .await?;
            Ok(First::Queued(waits.id))
        }
    }
}

/// After a change of a storage connection. The copies in its old folder say nothing about the new one.
pub async fn place_changed(connection: &StorageConnection) -> laravel::Result<()> {
    let first = Box::pin(db::transaction(async |_| match locked_plan().await? {
        Some(mut plan) if plan.storage_connection_id == Some(connection.id) => Box::pin(first_in(&mut plan)).await,
        _ => Ok(First::Nothing),
    }))
    .await?;
    if let First::Queued(id) = first {
        send(id).await;
    }
    Ok(())
}

/// The storage that was named, or the only one there is.
async fn chosen(team: &Team, storage: Option<Uuid>) -> laravel::Result<StorageConnection> {
    let of_team = StorageConnection::query().filter(StorageConnection::team_id.eq(team.id));
    let mut found = match storage {
        Some(id) => of_team.filter(StorageConnection::public_id.eq(id)),
        None => of_team,
    }
    .order_by(StorageConnection::id)
    .lock_for_update()
    .get()
    .await?;
    match (found.pop(), found.is_empty()) {
        (Some(connection), true) => Ok(connection),
        (None, _) if storage.is_none() => invalid!(storage => "Connect a storage first."),
        _ => invalid!(storage => "Choose one of this team's storage connections."),
    }
}

async fn new_plan(user: &User, connection: &StorageConnection, zone: &str) -> laravel::Result<PanelCopyPlan> {
    let (public_key, private_key) = backup_keys::generate();
    let now = laravel::now().timestamp();
    let mut plan = create!(PanelCopyPlan {
        storage_connection_id: Some(connection.id),
        public_key,
        private_key,
        time_zone: zone,
        turned_on_at: now,
        turned_on_by: &user.name,
        next_run_at: now,
    })
    .await?;
    let next_run_at = PanelCopyPlan::next_run(zone, plan.public_id, now)?;
    update!(plan { next_run_at }).await?;
    Ok(plan)
}

/// The folder where the plan sends the copies.
async fn folder(plan: &PanelCopyPlan) -> laravel::Result<Option<String>> {
    let connection = StorageConnection::query()
        .find(plan.storage_connection_id.unwrap_or_default())
        .await?;
    Ok(connection.map(|connection| connection.object_key("panel/")))
}

/// Whether a copy is where the plan sends them, or was going there.
fn is_here(copy: &PanelCopy, plan: &PanelCopyPlan, folder: Option<&str>) -> bool {
    let key = copy.object_key.as_deref();
    copy.storage_connection_id == plan.storage_connection_id
        && folder.is_some_and(|folder| key.is_none_or(|key| key.starts_with(folder)))
}

/// The newest good copy where the plan sends them. Copies in another storage or folder say nothing about this one:
/// the recovery file leads only here.
pub async fn last_good(plan: &PanelCopyPlan) -> laravel::Result<Option<PanelCopy>> {
    let folder = folder(plan).await?;
    let good = PanelCopy::good()
        .filter(PanelCopy::storage_connection_id.eq(plan.storage_connection_id))
        .get()
        .await?;
    Ok(good.into_iter().find(|copy| is_here(copy, plan, folder.as_deref())))
}

/// One more copy because the owner asked for it. A second try that waits for its time starts now.
pub async fn copy_now(user: &User) -> laravel::Result<()> {
    let team = first_team().await?;
    let copy = Box::pin(db::transaction(async |_| {
        let Some(plan) = locked_plan().await? else {
            invalid!(copy => "Turn on the nightly copy first.");
        };
        if plan.storage_connection_id.is_none() {
            invalid!(copy => NO_STORAGE);
        }
        let copy = match PanelCopy::active().lock_for_update().first().await? {
            Some(mut waits) if waits.status == BackupStatus::Queued => {
                update!(waits {
                    start_after: None::<Timestamp>
                })
                .await?;
                waits
            }
            Some(_) => invalid!(copy => "A copy of Sokmo is already on its way."),
            None => enqueue(&plan, BackupTrigger::Manual, &user.name, 1, None).await?,
        };
        AuditLog::for_team(user, team.id, "panel_copy.start", "Sokmo", "succeeded", None).await?;
        Ok(copy)
    }))
    .await?;
    send(copy.id).await;
    Ok(())
}

/// Call it with the plan locked and no copy on its way.
async fn enqueue(
    plan: &PanelCopyPlan,
    trigger: BackupTrigger,
    actor: &str,
    attempt: i16,
    start_after: Option<Timestamp>,
) -> laravel::Result<PanelCopy> {
    create!(PanelCopy {
        storage_connection_id: plan.storage_connection_id,
        trigger,
        actor,
        attempt,
        status: BackupStatus::Queued,
        release: panel_updates::running_version(),
        start_after,
    })
    .await
}

/// The minute's check sends it too, so a queue that is down only delays it.
async fn send(copy_id: u64) {
    if let Err(error) = (CopyPanel { copy_id }).dispatch().await {
        tracing::warn!(copy_id, %error, "could not queue the copy of the panel");
    }
}

/// Every minute: starts what is due, and ends what a dead worker left.
pub async fn move_along() -> laravel::Result<()> {
    let now = laravel::now();
    let silent = PanelCopy::query()
        .filter(PanelCopy::status.eq(BackupStatus::Running))
        .filter(PanelCopy::seen_at.le(now.minus(PANEL_COPY_LOST_MINUTES.minutes()).timestamp()))
        .pluck(PanelCopy::id)
        .await?;
    for id in silent {
        Box::pin(finish(id, Err(LOST.to_owned()))).await?;
    }
    Box::pin(start_due()).await?;
    let now = now.timestamp();
    let waiting = PanelCopy::query()
        .filter(PanelCopy::status.eq(BackupStatus::Queued))
        .filter(PanelCopy::start_after.is_null() | PanelCopy::start_after.le(now))
        .pluck(PanelCopy::id)
        .await?;
    for id in waiting {
        send(id).await;
    }
    if left_behind().exists().await? {
        TidyPanelCopies.dispatch().await?;
    }
    Ok(())
}

/// Nights that were missed while the panel was off become one, because one new copy is as good as three.
async fn start_due() -> laravel::Result<()> {
    db::transaction(async |_| {
        let now = laravel::now().timestamp();
        let Some(mut plan) = locked_plan().await?.filter(|plan| plan.next_run_at <= now) else {
            return Ok(());
        };
        // It gets its turn as soon as the one on its way has ended.
        if plan.storage_connection_id.is_none() || PanelCopy::active().exists().await? {
            return Ok(());
        }
        enqueue(&plan, BackupTrigger::Schedule, "The schedule", 1, None).await?;
        let next_run_at = PanelCopyPlan::next_run(&plan.time_zone, plan.public_id, now)?;
        update!(plan { next_run_at }).await?;
        Ok(())
    })
    .await
}

/// Why there is no copy.
enum Trouble {
    /// In words safe to show.
    Known(String),
    Broken(laravel::Error),
}

impl From<StorageError> for Trouble {
    fn from(error: StorageError) -> Self {
        Self::Known(error.to_string())
    }
}

impl From<DumpProblem> for Trouble {
    fn from(problem: DumpProblem) -> Self {
        Self::Known(problem.to_string())
    }
}

impl From<laravel::Error> for Trouble {
    fn from(error: laravel::Error) -> Self {
        Self::Broken(error)
    }
}

/// What storage gave back.
struct Whole {
    bytes: u64,
    sha256: String,
}

/// Makes one copy that waits. A worker that comes second finds that it runs already.
pub async fn run(dumper: &PanelDumper, resolver: &Resolver, id: u64) -> laravel::Result<()> {
    // The check of the next minute sends it again.
    if PanelCopy::query().filter(PanelCopy::unknown_work()).exists().await? {
        return Ok(());
    }
    let now = laravel::now().timestamp();
    let waiting = PanelCopy::query()
        .filter(PanelCopy::id.eq(id) & PanelCopy::status.eq(BackupStatus::Queued))
        .filter(PanelCopy::start_after.is_null() | PanelCopy::start_after.le(now));
    let won = once(update!(waiting {
        status: BackupStatus::Running,
        release: panel_updates::running_version(),
        started_at: Some(now),
        seen_at: Some(now),
    }))
    .await?;
    if won == 0 {
        return Ok(());
    }
    let made = match Box::pin(make(dumper, resolver, id)).await {
        Ok(whole) => Ok(whole),
        Err(Trouble::Known(reason)) => Err(reason),
        Err(Trouble::Broken(error)) => {
            tracing::error!(copy_id = id, %error, "the copy of the panel broke off");
            Err("Something in the panel went wrong. Its log has the reason.".to_owned())
        }
    };
    Box::pin(finish(id, made)).await?;
    Box::pin(tidy(resolver)).await
}

async fn make(dumper: &PanelDumper, resolver: &Resolver, id: u64) -> Result<Whole, Trouble> {
    let copy = PanelCopy::query()
        .with(PanelCopy::storage_connection)
        .find_or_fail(id)
        .await?;
    let plan = PanelCopyPlan::current().await?;
    let (Some(plan), Some(connection)) = (plan, copy.storage_connection.as_ref()) else {
        return Err(Trouble::Known(NO_STORAGE.to_owned()));
    };
    let bucket = storage::open(connection, resolver).await?;
    let mut dump = dumper.start().await??;
    let mut sealer = Sealer::new(&plan.public_key)?;
    let mut life = Life {
        id,
        next: Instant::now() + ALIVE_EVERY,
    };
    // The first bytes come once `pg_dump` has its view of the database. Before that the row must not name its
    // file: a panel that starts from this copy would take it for the rest of a broken one, and remove it.
    let mut piece = vec![0; PIECE_BYTES];
    let mut read = life.during(dump.next(&mut piece)).await??;

    // Without its two ends the name is the one that `ops/restore.sh` takes. The first of them belongs to this copy
    // alone, so that no other panel and no clock that went back writes over it.
    let began = copy.started_at.unwrap_or(copy.created_at).strftime("%Y%m%dT%H%M%SZ");
    let own = copy.public_id.simple().to_string().split_off(24);
    let key = connection.object_key(&format!("panel/sokmo-{began}-{}.dump.{own}.age", copy.release));
    // Saved first: storage can open the upload without the panel hearing so.
    let this = || PanelCopy::query().filter(PanelCopy::id.eq(id));
    update!(this() {
        object_key: Some(&key),
        upload_open: true,
    })
    .await?;
    let upload = bucket.begin(&key).await?;
    update!(this() {
        upload_id: Some(&upload)
    })
    .await?;

    let mut sending = Sending {
        life,
        bucket: &bucket,
        key: &key,
        upload: &upload,
        rests: &dumper.rests,
        parts: Vec::new(),
        bytes: 0,
        sum: Sha256::new(),
    };
    let mut start = Vec::new();
    while let Some(size) = read {
        if start.len() < MAGIC.len() {
            start.extend_from_slice(&piece[..size]);
        }
        sealer.write(&piece[..size])?;
        while let Some(part) = sealer.take(PART_BYTES) {
            sending.send(&part).await?;
        }
        read = sending.life.during(dump.next(&mut piece)).await??;
    }
    if !start.starts_with(MAGIC) {
        return Err(DumpProblem::Failed.into());
    }
    let mut rest = sealer.finish()?;
    while !rest.is_empty() {
        let next = rest.split_off(rest.len().min(PART_BYTES));
        sending.send(&rest).await?;
        rest = next;
    }
    sending.close().await
}

/// An upload on its way.
struct Sending<'a> {
    life: Life,
    bucket: &'a Bucket<'a>,
    key: &'a str,
    upload: &'a str,
    rests: &'a [Duration],
    parts: Vec<Part>,
    bytes: u64,
    sum: Sha256,
}

impl Sending<'_> {
    async fn send(&mut self, part: &[u8]) -> Result<(), Trouble> {
        let number = self.parts.len() + 1;
        if number > MAX_PARTS {
            return Err(Trouble::Known(
                "The panel's database is too large for one copy.".to_owned(),
            ));
        }
        let mut rests = self.rests.iter();
        let sent = loop {
            let sent = self.bucket.put_part(self.key, self.upload, number, part);
            match self.life.during(sent).await? {
                Err(error) if error.unsure => match rests.next() {
                    Some(rest) => sleep(*rest).await,
                    None => return Err(error.into()),
                },
                sent => break sent?,
            }
        };
        self.bytes += sent.bytes;
        self.sum.update(part);
        self.parts.push(sent);
        Ok(())
    }

    /// Puts the parts together once storage has all of them, and reads the file back.
    async fn close(mut self) -> Result<Whole, Trouble> {
        let not_whole = || {
            Trouble::Known(
                "Storage did not keep the copy as Sokmo sent it. Sokmo does not count it and removes it.".to_owned(),
            )
        };
        let stored = self.life.during(self.bucket.parts(self.key, self.upload)).await??;
        let sizes = |parts: &[Part]| -> Vec<_> { parts.iter().map(|part| (part.number, part.bytes)).collect() };
        if sizes(&stored) != sizes(&self.parts) {
            return Err(not_whole());
        }
        let completed = self.bucket.complete(self.key, self.upload, &stored);
        match self.life.during(completed).await? {
            Err(error) if !error.unsure => return Err(error.into()),
            // What it reads back says whether storage did it.
            _ => {}
        }
        let (bytes, sha256) = self.life.during(self.bucket.sum(self.key)).await??;
        if bytes != self.bytes || sha256 != hex::encode(self.sum.finalize()) {
            return Err(not_whole());
        }
        Ok(Whole { bytes, sha256 })
    }
}

/// Says that the worker is there, however long one step takes and however many there are.
struct Life {
    id: u64,
    next: Instant,
}

impl Life {
    async fn during<T, E>(&mut self, step: impl Future<Output = Result<T, E>>) -> Result<Result<T, E>, Trouble> {
        let mut step = pin!(step);
        loop {
            tokio::select! {
                biased;
                () = sleep_until(self.next) => {
                    alive(self.id).await?;
                    self.next = Instant::now() + ALIVE_EVERY;
                }
                done = &mut step => return Ok(done),
            }
        }
    }
}

/// A sign of life. A worker that was given up in between stops here.
async fn alive(id: u64) -> Result<(), Trouble> {
    let running = PanelCopy::query().filter(PanelCopy::id.eq(id) & PanelCopy::status.eq(BackupStatus::Running));
    let changed = update!(running {
        seen_at: Some(laravel::now().timestamp())
    })
    .await?;
    if changed == 0 {
        return Err(Trouble::Known(LOST.to_owned()));
    }
    Ok(())
}

/// Writes down how a copy ended. The schedule gets a second try.
async fn finish(id: u64, made: Result<Whole, String>) -> laravel::Result<()> {
    let team = first_team().await?;
    let next = db::transaction(async |_| {
        let plan = locked_plan().await?;
        let copy = PanelCopy::query()
            .filter(PanelCopy::id.eq(id))
            .lock_for_update()
            .first()
            .await?;
        let (Some(mut plan), Some(mut copy)) = (plan, copy) else {
            return Ok(First::Nothing);
        };
        let now = laravel::now();
        if copy.status != BackupStatus::Running {
            // It was given up, so its file is no copy either.
            if copy.status == BackupStatus::Failed && copy.object_key.is_some() {
                update!(copy {
                    upload_open: true,
                    clean_up_at: Some(now.timestamp()),
                })
                .await?;
            }
            return Ok(First::Nothing);
        }
        // One that went to another place than the one of now says nothing about it.
        let here = is_here(&copy, &plan, folder(&plan).await?.as_deref());
        let mut meta = json!({});
        match made {
            Ok(Whole { bytes, sha256 }) => {
                meta["bytes"] = json!(bytes);
                update!(copy {
                    status: BackupStatus::Succeeded,
                    bytes: Some(i64::try_from(bytes)?),
                    sha256: Some(sha256),
                    upload_id: None::<String>,
                    upload_open: false,
                    finished_at: Some(now.timestamp()),
                })
                .await?;
                if here {
                    update!(plan {
                        failing_since: None::<Timestamp>
                    })
                    .await?;
                }
            }
            Err(reason) => {
                meta["reason"] = json!(reason);
                update!(copy {
                    status: BackupStatus::Failed,
                    error: Some(reason),
                    finished_at: Some(now.timestamp()),
                    clean_up_at: copy.upload_open.then(|| now.timestamp()),
                })
                .await?;
                if here {
                    Box::pin(after_failure(&copy, &mut plan)).await?;
                }
            }
        }
        create!(AuditLog {
            team_id: team.id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: "panel_copy.finish",
            target: "Sokmo",
            result: if copy.status == BackupStatus::Succeeded {
                "succeeded"
            } else {
                "failed"
            },
            meta: Some(meta),
        })
        .await?;
        if here || plan.storage_connection_id.is_none() {
            return Ok(First::Nothing);
        }
        Box::pin(first_in(&mut plan)).await
    })
    .await?;
    if let First::Queued(id) = next {
        send(id).await;
    }
    Ok(())
}

async fn after_failure(copy: &PanelCopy, plan: &mut PanelCopyPlan) -> laravel::Result<()> {
    if copy.trigger != BackupTrigger::Schedule {
        return Ok(());
    }
    if copy.attempt < 2 {
        let at = laravel::now().plus(RETRY_MINUTES.minutes()).timestamp();
        enqueue(plan, BackupTrigger::Schedule, "The schedule", 2, Some(at)).await?;
    } else if plan.failing_since.is_none() {
        update!(plan {
            failing_since: copy.finished_at
        })
        .await?;
    }
    Ok(())
}

/// What storage may still hold and no copy needs.
fn left_behind() -> db::Builder<PanelCopy> {
    PanelCopy::query()
        .filter(PanelCopy::status.is_in([BackupStatus::Failed, BackupStatus::Expired]))
        .filter(PanelCopy::clean_up_at.le(laravel::now().timestamp()))
}

/// After each copy and every hour: removes what failed copies left in storage, and the copies past their time.
pub async fn tidy(resolver: &Resolver) -> laravel::Result<()> {
    let left = left_behind()
        .with(PanelCopy::storage_connection)
        .order_by(PanelCopy::id)
        .get()
        .await?;
    for copy in left {
        // Storage may have it still, and since then the new ones can have begun to fail.
        if copy.status == BackupStatus::Expired && !old_may_go().await? {
            continue;
        }
        Box::pin(remove(resolver, copy)).await?;
    }
    // One after the other, and each asks the rules again. Storage that has a problem gets no more questions.
    while let Some(copy) = Box::pin(take_old()).await? {
        if !Box::pin(remove(resolver, copy)).await? {
            break;
        }
    }
    Ok(())
}

/// The good copies after the last three, while old ones may go. None of them while the copies fail, or when the
/// newest good one where they go now is older than two days: then the old ones may soon be all there is.
async fn beyond_the_last(plan: &PanelCopyPlan) -> laravel::Result<Option<Vec<PanelCopy>>> {
    if plan.failing_since.is_some() {
        return Ok(None);
    }
    let recent = laravel::now().minus(MISSING_AFTER_DAYS.days()).timestamp();
    let mut good: Vec<_> = PanelCopy::good()
        .with(PanelCopy::storage_connection)
        .get()
        .await?
        .into_iter()
        .collect();
    let folder = folder(plan).await?;
    let works = good
        .iter()
        .any(|copy| is_here(copy, plan, folder.as_deref()) && copy.started_at.is_some_and(|at| at > recent));
    let enough = works && good.len() >= ALWAYS_KEPT;
    Ok(enough.then(|| good.split_off(ALWAYS_KEPT)))
}

async fn old_may_go() -> laravel::Result<bool> {
    match PanelCopyPlan::current().await? {
        Some(plan) => Ok(beyond_the_last(&plan).await?.is_some()),
        None => Ok(false),
    }
}

/// Takes the oldest copy that is older than 14 days, when [`beyond_the_last`] says that it may go.
async fn take_old() -> laravel::Result<Option<PanelCopy>> {
    let now = laravel::now();
    let old = now.minus(i64::from(PANEL_COPY_KEEP_DAYS).days()).timestamp();
    db::transaction(async |_| {
        let Some(plan) = locked_plan().await? else {
            return Ok(None);
        };
        let past = beyond_the_last(&plan)
            .await?
            .unwrap_or_default()
            .into_iter()
            .rfind(|copy| {
                copy.started_at.is_some_and(|at| at < old) && copy.clean_up_at.is_none_or(|at| at <= now.timestamp())
            });
        let Some(mut copy) = past else {
            return Ok(None);
        };
        // Until storage was asked it stays a good copy, see `remove`.
        update!(copy {
            clean_up_at: Some(now.plus(RETRY_HOURS.hours()).timestamp())
        })
        .await?;
        Ok(Some(copy))
    })
    .await
}

/// Removes one copy from storage, or what is left of it. The answer says whether that worked.
async fn remove(resolver: &Resolver, copy: PanelCopy) -> laravel::Result<bool> {
    let this = || PanelCopy::query().filter(PanelCopy::id.eq(copy.id));
    let old = copy.status != BackupStatus::Failed;
    let removed = match (copy.storage_connection.as_ref(), &copy.object_key) {
        (Some(connection), Some(key)) if old => match storage::open(connection, resolver).await {
            Ok(bucket) => {
                // From here on the file may be gone, also when no answer comes.
                update!(this() {
                    status: BackupStatus::Expired,
                    deletion_sent_at: Some(copy.deletion_sent_at.unwrap_or_else(|| laravel::now().timestamp())),
                })
                .await?;
                bucket.delete(key).await
            }
            Err(error) => Err(error),
        },
        (Some(connection), Some(key)) => {
            let swept = backups::sweep(connection, resolver, key, copy.upload_id.as_deref());
            Box::pin(timeout(SWEEP_TIME, swept))
                .await
                .unwrap_or_else(|_| Err(StorageError::unfinished()))
        }
        _ => Ok(()),
    };
    match removed {
        Ok(()) if old => {
            this().delete().await?;
            Ok(true)
        }
        Ok(()) => {
            update!(this() {
                upload_open: false,
                upload_id: None::<String>,
                clean_up_at: None::<Timestamp>,
            })
            .await?;
            Ok(true)
        }
        Err(error) => {
            tracing::warn!(copy_id = copy.id, %error, "could not remove a copy of the panel from storage");
            // Storage said no, or was not asked, and never before: the file is there, so the copy is a good one.
            let untouched = old && !error.unsure && copy.deletion_sent_at.is_none();
            update!(this() {
                clean_up_at: Some(laravel::now().plus(RETRY_HOURS.hours()).timestamp())
            })
            .await?;
            if untouched {
                update!(this() {
                    status: BackupStatus::Succeeded,
                    deletion_sent_at: None::<Timestamp>,
                })
                .await?;
            }
            Ok(false)
        }
    }
}

/// Every minute: tells the first team once that the copies fail, that there is no good one, and that they work
/// again. The message and the note that it was sent are saved together, behind a lock.
pub async fn tell() -> laravel::Result<()> {
    if PanelCopyPlan::current().await?.is_none() {
        return Ok(());
    }
    let team = first_team().await?;
    db::transaction(async |_| {
        let Some(mut plan) = locked_plan().await? else {
            return Ok(());
        };
        let now = laravel::now();
        let recently = now.minus(TOLD_EVERY_MINUTES.minutes()).timestamp();
        let long_ago = now.minus(MISSING_AFTER_DAYS.days()).timestamp();
        let now = now.timestamp();
        let may = |told: Option<Timestamp>| told.is_none_or(|at| at <= recently);
        let last_good = last_good(&plan).await?;
        let last_good_at = last_good.as_ref().and_then(|copy| copy.started_at);

        let failed = plan
            .failing_since
            .is_some_and(|since| plan.failed_told_at.is_none_or(|told| told < since));
        if failed && may(plan.failed_told_at) {
            update!(plan {
                failed_told_at: Some(now)
            })
            .await?;
            let reason = PanelCopy::query()
                .filter(PanelCopy::status.eq(BackupStatus::Failed))
                .order_by(PanelCopy::id.desc())
                .first()
                .await?
                .and_then(|copy| copy.error);
            Box::pin(notify(panel_copy_failed(team.id, reason.as_deref()))).await?;
        }

        let since = last_good_at.max(Some(plan.turned_on_at));
        let good_since = last_good.and_then(|copy| copy.finished_at);
        let fresh = good_since.max(Some(plan.turned_on_at));
        let missing =
            since.is_some_and(|at| at <= long_ago) && plan.missing_told_at.is_none_or(|told| Some(told) < fresh);
        if missing && may(plan.missing_told_at) {
            update!(plan {
                missing_told_at: Some(now)
            })
            .await?;
            Box::pin(notify(panel_copy_missing(team.id, last_good_at))).await?;
        }

        let told = plan.failed_told_at.max(plan.missing_told_at);
        let heard = plan.recovered_told_at.is_some_and(|heard| Some(heard) >= told);
        // Another storage is no copy yet, so only one that arrived after the bad news counts.
        let recovered = plan.failing_since.is_none() && told.is_some() && !heard && good_since >= told;
        if recovered && may(plan.recovered_told_at) {
            let told_failed = plan
                .failed_told_at
                .is_some_and(|at| plan.recovered_told_at.is_none_or(|heard| heard < at));
            update!(plan {
                recovered_told_at: Some(now)
            })
            .await?;
            Box::pin(notify(panel_copy_works(team.id, told_failed))).await?;
        }
        Ok(())
    })
    .await
}
