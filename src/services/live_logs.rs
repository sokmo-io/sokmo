//! Logs that people watch. Each watched log has one program on its server that follows the journal,
//! and everybody who watches that log reads from the same buffer in the panel.
//!
//! The follow ends a moment after the last watcher left. Its program cannot stay behind: it ends when
//! the connection does, and after [`follow::LONGEST`] in any case.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use laravel::container::singleton;
use laravel::task;
use serde::Serialize;
use sokmo_engine::agent::{self, FOLLOW_AGENT, follow};
use sokmo_engine::{OutputStream, RunningCommand, SiteTarget};
use tokio::sync::watch;
use tokio::time::Instant;

use crate::actions::site_logs::{Cleaner, Entry, Line, missing_file};
use crate::models::{DaemonKind, Server, Site};
use crate::services::commands;
use crate::services::remote::{Connection, Remote};
use crate::support::redact::Redactor;

/// What someone sees who starts to watch.
const FIRST_LINES: u32 = 200;
/// What the panel keeps of one log. Who reads slower than this misses lines, and is told so.
const MOST_LINES: u64 = 2000;
const MOST_BYTES: usize = 2 * 1024 * 1024;
/// The most that goes to a page at once.
const BATCH_LINES: usize = 500;
const BATCH_BYTES: usize = 64 * 1024;
const CATCH_UP_LIMIT: Duration = Duration::from_secs(15);

#[derive(Clone, Copy)]
pub struct Settings {
    /// How many different logs the panel follows, and how many one person may have open.
    pub logs: usize,
    pub per_person: usize,
    /// How long a log is followed after the last watcher left.
    pub linger: Duration,
    /// How long one stream may last. The page then opens the next one.
    pub longest_stream: Duration,
    /// How often an open stream looks whether its reader may still read.
    pub rights: Duration,
    /// How often the site's workers and secrets are read again, and how old they may be for new lines.
    pub refresh: Duration,
    pub fresh: Duration,
    /// The first pause after a server that did not answer. It doubles up to 30 seconds.
    pub retry: Duration,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            logs: 20,
            per_person: 6,
            linger: Duration::from_secs(10),
            longest_stream: Duration::from_secs(30 * 60),
            rights: Duration::from_secs(30),
            refresh: Duration::from_secs(15),
            fresh: Duration::from_secs(2),
            retry: Duration::from_secs(2),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Opening,
    Live,
    /// The server does not answer. The panel keeps trying.
    Silent,
    /// The server answers, but not with a log.
    Unreadable,
    /// The site has no such process.
    Missing,
    Ended(End),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum End {
    /// The reader may not read this any more.
    Access,
    /// The site or its server is gone.
    Removed,
    /// The server's agent cannot follow a log.
    Agent,
    LimitLogs,
    LimitPerson,
    /// Nothing is wrong: the page opens the next stream.
    Renew,
}

/// Why lines are missing in front of an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Gap {
    /// The last line that the reader saw is not in the journal any more.
    Gone,
    /// More was written since than the panel reads again.
    Behind,
}

#[derive(Debug, Default, Serialize)]
pub struct Batch {
    pub lines: Vec<Line>,
    /// Lines that came before these and are not shown.
    pub skipped: u64,
    /// The page starts again from these lines.
    pub start: Option<Gap>,
    #[serde(skip)]
    pub cursor: String,
}

#[derive(Debug)]
pub enum Update {
    Lines(Batch),
    State {
        status: Status,
        /// How many lines come right after this.
        waiting: u64,
        /// Older lines exist that the panel did not read.
        partial: bool,
    },
    End(End),
}

type Key = (u64, DaemonKind);

pub struct LiveLogs {
    pub settings: Settings,
    logs: Arc<Mutex<HashMap<Key, Log>>>,
}

struct Log {
    follow: Arc<Follow>,
    seats: HashMap<u64, Seat>,
}

struct Seat {
    person: u64,
    since: Instant,
}

struct Follow {
    key: Key,
    ring: Mutex<Ring>,
    changed: watch::Sender<()>,
    seats_changed: watch::Sender<()>,
}

struct Ring {
    entries: VecDeque<Numbered>,
    /// The number of the next line. A number that no entry has is a line that was left out.
    next: u64,
    bytes: usize,
    /// The entry before the first one here.
    before: Option<String>,
    partial: bool,
    /// Everything that was in the journal at the start is here.
    complete: bool,
    status: Status,
}

struct Numbered {
    first: u64,
    gap: Option<Gap>,
    entry: Entry,
}

impl Numbered {
    fn end(&self) -> u64 {
        self.first + self.entry.lines.len() as u64
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether the server's agent can follow a log.
pub fn supported(server: &Server) -> bool {
    server.ssh_user == agent::USER
        && server
            .agent_version
            .as_deref()
            .and_then(|version| agent::parse_version(&format!("sokmo-agent {version}")))
            .is_some_and(|version| version >= FOLLOW_AGENT)
}

#[singleton]
async fn live_logs() -> laravel::Result<LiveLogs> {
    Ok(LiveLogs::new(Settings::default()))
}

impl LiveLogs {
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            logs: Arc::default(),
        }
    }

    /// Starts to watch a log: from the entry after `after`, or with the newest lines.
    pub fn watch(&self, person: u64, site: &Site, kind: DaemonKind, after: Option<String>) -> Result<Watcher, End> {
        let key = (site.id, kind);
        let mut logs = lock(&self.logs);
        // A stream is over by then, also one whose browser stopped reading.
        let recent = |seat: &Seat| seat.since.elapsed() < self.settings.longest_stream + Duration::from_secs(60);
        let open = logs.values().flat_map(|log| log.seats.values());
        if open.filter(|seat| seat.person == person && recent(seat)).count() >= self.settings.per_person {
            return Err(End::LimitPerson);
        }
        if !logs.contains_key(&key) {
            if logs.len() >= self.settings.logs {
                return Err(End::LimitLogs);
            }
            let follow = Arc::new(Follow::new(key, after.clone()));
            let keeper = Keeper {
                follow: follow.clone(),
                logs: self.logs.clone(),
                settings: self.settings,
            };
            task::spawn(keeper.run(after.clone()));
            logs.insert(
                key,
                Log {
                    follow,
                    seats: HashMap::new(),
                },
            );
        }
        let log = logs.get_mut(&key).expect("it was just added");
        let seat = log.seats.keys().max().map_or(0, |seat| seat + 1);
        log.seats.insert(
            seat,
            Seat {
                person,
                since: Instant::now(),
            },
        );
        log.follow.seats_changed.send_replace(());

        let ring = lock(&log.follow.ring);
        let position = match &after {
            Some(cursor) => ring.after(cursor),
            None => Some(ring.newest(u64::from(FIRST_LINES))),
        };
        let changed = log.follow.changed.subscribe();
        drop(ring);
        Ok(Watcher {
            follow: log.follow.clone(),
            logs: self.logs.clone(),
            seat,
            changed,
            position: position.unwrap_or_default(),
            fresh: after.is_none(),
            missing_from: if position.is_none() { after } else { None },
            caught_up: VecDeque::new(),
            gap: None,
            told: None,
        })
    }

    /// How many logs are followed now.
    pub fn followed(&self) -> usize {
        lock(&self.logs).len()
    }
}

/// One reader of a log. It has a place in the shared buffer and nothing of its own, so a reader that
/// does not read costs nothing.
pub struct Watcher {
    follow: Arc<Follow>,
    logs: Arc<Mutex<HashMap<Key, Log>>>,
    seat: u64,
    changed: watch::Receiver<()>,
    position: u64,
    /// It wants the newest lines and has not looked yet whether enough of them are here.
    fresh: bool,
    /// The last entry that was seen, when the buffer starts after it.
    missing_from: Option<String>,
    caught_up: VecDeque<Entry>,
    gap: Option<Gap>,
    told: Option<Status>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let mut logs = lock(&self.logs);
        if let Some(log) = logs.get_mut(&self.follow.key)
            && Arc::ptr_eq(&log.follow, &self.follow)
        {
            log.seats.remove(&self.seat);
            self.follow.seats_changed.send_replace(());
        }
    }
}

impl Watcher {
    /// Waits for what the reader does not know yet. Nothing is lost when it is cancelled.
    pub async fn next(&mut self) -> Update {
        if let Some(cursor) = self.missing_from.clone() {
            let read = task::timeout(CATCH_UP_LIMIT, self.follow.catch_up(&cursor)).await;
            match read {
                Ok(Ok((entries, position))) => {
                    self.caught_up = entries.into();
                    self.position = position;
                }
                failed => {
                    self.gap = Some(match failed {
                        Ok(Err(CatchUp::Gap(gap))) => gap,
                        Ok(Err(CatchUp::Failed(error))) => {
                            laravel::report(error);
                            Gap::Behind
                        }
                        _ => Gap::Behind,
                    });
                    self.position = lock(&self.follow.ring).newest(u64::from(FIRST_LINES));
                }
            }
            self.missing_from = None;
        }
        loop {
            self.changed.borrow_and_update();
            if self.fresh && lock(&self.follow.ring).complete {
                self.read_older().await;
                self.fresh = false;
            }
            if let Some(update) = self.take() {
                return update;
            }
            if self.changed.changed().await.is_err() {
                return Update::End(End::Renew);
            }
        }
    }

    /// A log that is followed from a returning reader's place on may have few lines or none.
    async fn read_older(&mut self) {
        let here = {
            let ring = lock(&self.follow.ring);
            self.position = ring.newest(u64::from(FIRST_LINES));
            if !ring.partial || ring.next - self.position >= u64::from(FIRST_LINES) {
                return;
            }
            ring.next - self.position
        };
        let read = self.follow.newest(FIRST_LINES + here as u32);
        match task::timeout(CATCH_UP_LIMIT, read).await {
            Ok(Ok(Some((entries, position)))) => {
                self.caught_up = entries.into();
                self.position = position;
            }
            Ok(Err(error)) => laravel::report(error),
            _ => {}
        }
    }

    fn take(&mut self) -> Option<Update> {
        let ring = lock(&self.follow.ring);
        if self.told != Some(ring.status) && !matches!(ring.status, Status::Ended(_)) {
            self.told = Some(ring.status);
            let read: usize = self.caught_up.iter().map(|entry| entry.lines.len()).sum();
            let here = if ring.complete { ring.next - self.position } else { 0 };
            return Some(Update::State {
                status: ring.status,
                waiting: read as u64 + here,
                partial: ring.partial && self.caught_up.is_empty(),
            });
        }
        if !self.caught_up.is_empty() {
            let mut batch = Batch::default();
            while let Some(entry) = self.caught_up.pop_front_if(|entry| batch.has_room(entry)) {
                batch.add(entry);
            }
            return Some(Update::Lines(batch));
        }
        // The lines that were there already come together, so the page can place them.
        if ring.complete
            && let Some(mut batch) = ring.read(&mut self.position)
        {
            batch.start = batch.start.or(self.gap.take());
            return Some(Update::Lines(batch));
        }
        match ring.status {
            Status::Ended(end) => Some(Update::End(end)),
            _ => None,
        }
    }
}

impl Batch {
    fn has_room(&self, entry: &Entry) -> bool {
        let bytes = |lines: &[Line]| lines.iter().map(|line| line.msg.len()).sum::<usize>();
        self.lines.is_empty()
            || self.lines.len() + entry.lines.len() <= BATCH_LINES
                && bytes(&self.lines) + bytes(&entry.lines) <= BATCH_BYTES
    }

    fn add(&mut self, entry: Entry) {
        self.lines.extend(entry.lines);
        self.cursor = entry.cursor;
    }
}

impl Ring {
    /// The place after the entry with this cursor.
    fn after(&self, cursor: &str) -> Option<u64> {
        if self.before.as_deref() == Some(cursor) {
            return Some(self.entries.front().map_or(self.next, |entry| entry.first));
        }
        let entry = self.entries.iter().rev().find(|entry| entry.entry.cursor == cursor);
        entry.map(Numbered::end)
    }

    fn newest(&self, lines: u64) -> u64 {
        let from = self.next.saturating_sub(lines);
        self.entries
            .iter()
            .map(|entry| entry.first)
            .find(|first| *first >= from)
            .unwrap_or(self.next)
    }

    fn read(&self, position: &mut u64) -> Option<Batch> {
        let from = self.entries.partition_point(|entry| entry.first < *position);
        let mut batch = Batch::default();
        for numbered in self.entries.iter().skip(from) {
            if batch.lines.is_empty() {
                batch.start = numbered.gap;
                batch.skipped = if numbered.gap.is_some() {
                    0
                } else {
                    numbered.first - *position
                };
            } else if numbered.gap.is_some() || numbered.first != *position || !batch.has_room(&numbered.entry) {
                break;
            }
            *position = numbered.end();
            batch.add(numbered.entry.clone());
        }
        (!batch.lines.is_empty()).then_some(batch)
    }

    fn add(&mut self, entry: Entry, gap: Option<Gap>) {
        let numbered = Numbered {
            first: self.next,
            gap,
            entry,
        };
        self.next = numbered.end();
        self.bytes += size(&numbered.entry);
        self.entries.push_back(numbered);
        while let Some(first) = self.entries.front()
            && self.entries.len() > 1
            && (self.next - first.first > MOST_LINES || self.bytes > MOST_BYTES)
        {
            self.bytes -= size(&first.entry);
            self.before = self.entries.pop_front().map(|old| old.entry.cursor);
        }
    }
}

fn size(entry: &Entry) -> usize {
    entry.cursor.len() + entry.lines.iter().map(|line| line.msg.len() + 64).sum::<usize>()
}

enum CatchUp {
    Gap(Gap),
    Failed(laravel::Error),
}

impl<E: Into<laravel::Error>> From<E> for CatchUp {
    fn from(error: E) -> Self {
        Self::Failed(error.into())
    }
}

impl Follow {
    fn new(key: Key, after: Option<String>) -> Self {
        Self {
            key,
            ring: Mutex::new(Ring {
                entries: VecDeque::new(),
                next: 0,
                bytes: 0,
                partial: after.is_some(),
                before: after,
                complete: false,
                status: Status::Opening,
            }),
            changed: watch::Sender::default(),
            seats_changed: watch::Sender::default(),
        }
    }

    fn set_status(&self, status: Status) {
        let mut ring = lock(&self.ring);
        if ring.status != status {
            ring.status = status;
            drop(ring);
            self.changed.send_replace(());
        }
    }

    fn add(&self, entries: Vec<Entry>, gap: &mut Option<Gap>) {
        if entries.is_empty() {
            return;
        }
        let mut ring = lock(&self.ring);
        // It starts again at the newest lines, so what is older is not here.
        ring.partial &= gap.is_none();
        for entry in entries {
            ring.add(entry, gap.take());
        }
        drop(ring);
        self.changed.send_replace(());
    }

    /// The newest lines up to where the shared buffer goes on. `None` when the two do not meet.
    async fn newest(&self, lines: u32) -> laravel::Result<Option<(Vec<Entry>, u64)>> {
        let site = Site::find_or_fail(self.key.0).await?;
        let target = site.target()?;
        let server = Server::find_or_fail(site.server_id).await?;
        let remote = laravel::resolve::<dyn Remote>().await?;
        let connection = remote.connect_for_poll(&server).await?;
        let command = commands::journal_entries(&target, self.key.1, lines, None, true);
        let mut running = connection.runner.run(&command).await?;
        let mut cleaner = Cleaner::new(&target, self.key.1, Redactor::for_site(&site));
        while let Some(line) = running.next_line().await {
            if line.stream == OutputStream::Stdout {
                cleaner.push(&line.text);
            }
        }
        let mut entries = cleaner.rest();
        let ring = lock(&self.ring);
        let meeting = entries
            .iter()
            .enumerate()
            .find_map(|(at, entry)| Some((at, ring.after(&entry.cursor)?)));
        Ok(meeting.map(|(at, position)| {
            entries.truncate(at + 1);
            (entries, position)
        }))
    }

    /// Reads what a returning reader missed, up to where the shared buffer goes on.
    async fn catch_up(&self, cursor: &str) -> Result<(Vec<Entry>, u64), CatchUp> {
        let site = Site::find_or_fail(self.key.0).await?;
        let target = site.target()?;
        let (_connection, mut running) = open(&site, &target, self.key.1, 1, Some(cursor)).await?;
        let mut cleaner = Cleaner::new(&target, self.key.1, Redactor::for_site(&site));
        let mut entries = Vec::new();
        let mut last = cursor.to_owned();
        let mut bytes = 0;
        while let Some(line) = running.next_line().await {
            match line.text.as_str() {
                _ if line.stream == OutputStream::Stderr => {}
                follow::CURSOR_GONE => return Err(CatchUp::Gap(Gap::Gone)),
                follow::CURSOR_BEHIND => return Err(CatchUp::Gap(Gap::Behind)),
                follow::FOLLOWING => break,
                json => {
                    cleaner.push(json);
                }
            }
            for entry in cleaner.ready() {
                last.clone_from(&entry.cursor);
                bytes += size(&entry);
                entries.push(entry);
                if bytes > 2 * MOST_BYTES {
                    return Err(CatchUp::Gap(Gap::Behind));
                }
                if let Some(position) = lock(&self.ring).after(&last) {
                    return Ok((entries, position));
                }
            }
        }
        for entry in cleaner.rest() {
            last.clone_from(&entry.cursor);
            entries.push(entry);
        }
        // The shared follow may still be a moment behind this read.
        let mut changed = self.changed.subscribe();
        loop {
            changed.borrow_and_update();
            if let Some(position) = lock(&self.ring).after(&last) {
                return Ok((entries, position));
            }
            changed.changed().await?;
        }
    }
}

/// Starts the agent's follow command. It runs for as long as what this returns lives.
async fn open(
    site: &Site,
    target: &SiteTarget,
    kind: DaemonKind,
    lines: u32,
    after: Option<&str>,
) -> laravel::Result<(Connection, RunningCommand)> {
    let server = Server::find_or_fail(site.server_id).await?;
    let remote = laravel::resolve::<dyn Remote>().await?;
    let connection = remote.connect_for_poll(&server).await?;
    let command = commands::follow_journal(target, kind, lines, after);
    let running = connection.runner.follow(&command).await?;
    Ok((connection, running))
}

/// Keeps one log's buffer filled for as long as someone watches it.
struct Keeper {
    follow: Arc<Follow>,
    logs: Arc<Mutex<HashMap<Key, Log>>>,
    settings: Settings,
}

/// Also when the task is cancelled or panics: the next watcher starts a new follow.
impl Drop for Keeper {
    fn drop(&mut self) {
        let mut logs = lock(&self.logs);
        if logs
            .get(&self.follow.key)
            .is_some_and(|log| Arc::ptr_eq(&log.follow, &self.follow))
        {
            logs.remove(&self.follow.key);
        }
        drop(logs);
        if !matches!(lock(&self.follow.ring).status, Status::Ended(_)) {
            self.follow.set_status(Status::Ended(End::Renew));
        }
    }
}

enum Stop {
    /// The agent's longest time is over.
    Again,
    /// The site has other processes now.
    Changed,
    Failed(Status),
    End(End),
}

/// What a follow keeps when its command starts again.
struct Progress {
    cleaner: Cleaner,
    workers: Vec<String>,
    /// The last entry that was read.
    last: Option<String>,
    gap: Option<Gap>,
    refreshed: Instant,
}

impl Keeper {
    async fn run(self, after: Option<String>) {
        let end = laravel::task::select! {
            () = self.unwatched() => End::Renew,
            end = self.keep(after) => end,
        };
        self.follow.set_status(Status::Ended(end));
    }

    /// Ends when nobody has watched for a moment.
    async fn unwatched(&self) {
        let mut changed = self.follow.seats_changed.subscribe();
        let longest = self.settings.longest_stream + Duration::from_secs(60);
        loop {
            changed.borrow_and_update();
            let watched = || {
                lock(&self.logs)
                    .get(&self.follow.key)
                    .is_some_and(|log| log.seats.values().any(|seat| seat.since.elapsed() < longest))
            };
            let now = watched();
            let wait = if now {
                Duration::from_secs(60)
            } else {
                self.settings.linger
            };
            if task::timeout(wait, changed.changed()).await.is_ok() || now {
                continue;
            }
            // Nobody can come in between: joining takes the same lock.
            let mut logs = lock(&self.logs);
            let empty = |log: &Log| log.seats.values().all(|seat| seat.since.elapsed() >= longest);
            if logs.get(&self.follow.key).is_none_or(empty) {
                logs.remove(&self.follow.key);
                return;
            }
        }
    }

    async fn keep(&self, after: Option<String>) -> End {
        let mut progress = None;
        let mut last = after;
        let mut pause = self.settings.retry;
        loop {
            let started = Instant::now();
            let stop = self.attempt(&mut progress, last.as_deref()).await;
            if let Some(progress) = &mut progress {
                // A line that waited for the rest of a secret.
                task::sleep(Duration::from_millis(300)).await;
                self.publish(progress);
                last.clone_from(&progress.last);
            }
            let status = match stop {
                Ok(Stop::End(end)) => return end,
                Ok(Stop::Changed) => continue,
                Ok(Stop::Again) if started.elapsed() > Duration::from_secs(5) => {
                    pause = self.settings.retry;
                    continue;
                }
                Ok(Stop::Again) => Status::Unreadable,
                Ok(Stop::Failed(status)) => status,
                Err(error) => {
                    laravel::report(error);
                    Status::Unreadable
                }
            };
            if started.elapsed() > Duration::from_secs(60) {
                pause = self.settings.retry;
            }
            self.follow.set_status(status);
            task::sleep(pause).await;
            pause = (pause * 2).min(Duration::from_secs(10));
        }
    }

    async fn attempt(&self, progress: &mut Option<Progress>, after: Option<&str>) -> laravel::Result<Stop> {
        let kind = self.follow.key.1;
        let Some(site) = Site::find(self.follow.key.0).await? else {
            return Ok(Stop::End(End::Removed));
        };
        if kind == DaemonKind::Worker && site.workers == 0 {
            return Ok(Stop::Failed(Status::Missing));
        }
        let Some(server) = Server::find(site.server_id).await? else {
            return Ok(Stop::End(End::Removed));
        };
        if !supported(&server) {
            return Ok(Stop::End(End::Agent));
        }
        let target = site.target()?;
        let workers = target.worker_units();
        let redactor = Redactor::for_site(&site);
        if let Some(progress) = progress.as_mut().filter(|progress| progress.workers == workers) {
            progress.cleaner.redact_with(redactor);
            progress.refreshed = Instant::now();
        } else {
            *progress = Some(Progress {
                cleaner: Cleaner::new(&target, kind, redactor),
                workers,
                last: after.map(str::to_owned),
                gap: None,
                refreshed: Instant::now(),
            });
        }
        let progress = progress.as_mut().expect("it was just set");

        let Ok((_connection, mut running)) = open(&site, &target, kind, FIRST_LINES, after).await else {
            return Ok(Stop::Failed(Status::Silent));
        };
        let missing_file = missing_file(&target, kind);
        let (mut missing, mut not_found) = (false, false);
        loop {
            let refresh = progress.refreshed + self.settings.refresh;
            let due = progress.cleaner.due().unwrap_or(refresh).min(refresh);
            let line = laravel::task::select! {
                line = running.next_line() => match line {
                    Some(line) => Some(line),
                    None => break,
                },
                () = tokio::time::sleep_until(due) => None,
            };
            let oldest = if line.is_some() || progress.cleaner.due().is_some() {
                self.settings.fresh
            } else {
                self.settings.refresh
            };
            if progress.refreshed.elapsed() >= oldest
                && let Some(stop) = self.refresh(progress).await?
            {
                return Ok(stop);
            }
            if let Some(line) = line {
                match line.text.as_str() {
                    text if line.stream == OutputStream::Stderr => missing |= text == missing_file,
                    follow::NOT_FOUND => not_found = true,
                    follow::CURSOR_GONE => progress.gap = Some(Gap::Gone),
                    follow::CURSOR_BEHIND => progress.gap = Some(Gap::Behind),
                    follow::FOLLOWING => {
                        // What still waits for the rest of a secret belongs to the start as well.
                        if progress.cleaner.due().is_some() {
                            task::sleep(Duration::from_millis(300)).await;
                            self.publish(progress);
                        }
                        lock(&self.follow.ring).complete = true;
                        self.follow
                            .set_status(if not_found { Status::Missing } else { Status::Live });
                    }
                    json => {
                        if !progress.cleaner.push(json) {
                            // Too long to read. Its number shows that a line is missing here.
                            lock(&self.follow.ring).next += 1;
                        }
                        if std::mem::take(&mut not_found) {
                            self.follow.set_status(Status::Live);
                        }
                    }
                }
            }
            self.publish(progress);
        }
        let exit = running.wait().await;
        Ok(match exit {
            Ok(exit) if exit.success() => Stop::Again,
            // What ssh itself says when the connection fails.
            Ok(exit) if exit.code == Some(255) => Stop::Failed(Status::Silent),
            Ok(_) if missing => Stop::Failed(Status::Missing),
            Ok(_) => Stop::Failed(Status::Unreadable),
            Err(_) => Stop::Failed(Status::Silent),
        })
    }

    fn publish(&self, progress: &mut Progress) {
        let entries = progress.cleaner.ready();
        if let Some(entry) = entries.last() {
            progress.last = Some(entry.cursor.clone());
        }
        self.follow.add(entries, &mut progress.gap);
    }

    /// The site's workers and secrets can change while someone watches.
    async fn refresh(&self, progress: &mut Progress) -> laravel::Result<Option<Stop>> {
        let Some(site) = Site::find(self.follow.key.0).await? else {
            return Ok(Some(Stop::End(End::Removed)));
        };
        progress.refreshed = Instant::now();
        if site.target()?.worker_units() != progress.workers && self.follow.key.1 == DaemonKind::Worker {
            return Ok(Some(Stop::Changed));
        }
        let redactor = Redactor::for_site(&site);
        if progress.cleaner.redactor() != &redactor {
            for numbered in &mut lock(&self.follow.ring).entries {
                for line in &mut numbered.entry.lines {
                    line.msg = redactor.redact(&line.msg);
                }
            }
            progress.cleaner.redact_with(redactor);
        }
        Ok(None)
    }
}
