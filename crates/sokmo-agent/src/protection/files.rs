//! Files that visitors send to a PHP site. PHP loads one file of Sokmo before each request and answers nothing
//! without it, so this looks after that file, and counts what it found. See `docs/decisions/0034-uploaded-files.md`.

use std::hash::Hasher;
use std::time::{Duration, Instant};

use anyhow::ensure;
use sokmo_engine::protection::{Files, MOST_FILES, Refusal, RefusedFile};
use sokmo_engine::{SiteFile, SiteFiles, uploads};

use super::*;
use crate::registry::glance;
use crate::{change, registry};

/// How long the old processes of PHP may still ask for the file after a reload. They have 10 seconds.
const OLD_PROCESSES: u64 = MINUTE;
/// How long a stop of PHP waits for another count.
const PATIENCE: Duration = Duration::from_secs(5);
/// No app takes more in one request, and the site's user can write any number.
const MOST_IN_A_LINE: u64 = 10_000;

fn pool_path(slug: &str) -> String {
    format!("/etc/systemd/system/{slug}-web.conf")
}

fn names(pool: &str, slug: &str) -> bool {
    let line = uploads::pool_line(slug);
    pool.lines().any(|known| known == line)
}

/// A change of protection or a repair must take effect even while requests run.
pub fn changes_check(host: &impl Host, record: &Record, php: &sokmo_engine::site::PhpFiles, old: &str) -> Result<bool> {
    let slug = &record.site.slug;
    Ok(owes_reload(host, record.site.id)?
        || names(old, slug) != names(&php.pool.contents, slug)
        || php
            .uploads
            .as_ref()
            .is_some_and(|file| record.installed.get(&file.path) != Some(&file.contents)))
}

/// Whether PHP loads the file, as the pool on the disk says it.
pub fn is_named(host: &impl Host, slug: &str) -> Result<bool> {
    let pool = host.config_lossy(&pool_path(slug))?;
    Ok(pool.is_some_and(|pool| names(&pool, slug)))
}

/// Whether the site has the check. The pool can have lost the name, and the record still says it.
pub fn belongs(host: &impl Host, id: u64, slug: &str) -> Result<bool> {
    let record = glance(host, id)?.filter(is_settled);
    Ok(record.is_some_and(|record| record.installed.contains_key(&uploads::file_path(slug))) || is_named(host, slug)?)
}

/// Whether nothing is left to do, or only that PHP loads the pool.
fn is_settled(record: &Record) -> bool {
    record.coming.keys().all(|path| *path == pool_path(&record.site.slug))
}

/// Whether PHP may have loaded another file or pool than the disk has. Then every change of the site reloads PHP,
/// and otherwise the count of every five minutes does.
pub fn owes_reload(host: &impl Host, id: u64) -> Result<bool> {
    host.exists(&registry::unloaded(id))
}

/// After a reload that succeeded. If this fails, the next count reloads PHP once more.
pub fn reloaded(host: &impl Host, id: u64) {
    if owes_reload(host, id).unwrap_or(false) {
        let _ = host.install(&registry::unloaded(id), None);
    }
}

/// Writes the file or its pool, where PHP can have loaded what is there. So first it says that a reload is owed:
/// afterwards nothing on the disk tells. When PHP `loads_now`, right after this, it goes on without.
fn put(host: &impl Host, id: u64, path: &str, text: &str, loads_now: bool) -> Result<()> {
    let owed = owes_reload(host, id)?;
    if !owed && let Err(error) = host.save(&registry::unloaded(id), b"") {
        ensure!(loads_now, error);
    }
    let done = host.install(path, Some(text));
    // An error can also come after the file is there.
    let there = || host.config_lossy(path).ok().flatten().as_deref() == Some(text);
    if done.is_err() && !owed && !(there() && readable(host, path).unwrap_or(true)) {
        reloaded(host, id);
    }
    done
}

/// Whether root wrote the file, and everybody can read it.
fn readable(host: &impl Host, path: &str) -> Result<bool> {
    let owner = host.owner(path)?;
    Ok(owner.is_some_and(|owner| owner.uid == 0 && owner.mode & 0o004 != 0))
}

/// What Sokmo wrote there for this site: during a change the new text, and the last good one.
fn texts(record: &Record) -> [Option<&String>; 2] {
    let path = uploads::file_path(&record.site.slug);
    [record.coming.get(&path), record.installed.get(&path)]
}

/// Whether PHP can load the file. A damaged one ends every request with an error, so it has to be one of these.
/// One that the agent cannot read is damaged too, whatever the reason.
fn loads(host: &impl Host, slug: &str, good: &[Option<&String>]) -> bool {
    let path = uploads::file_path(slug);
    let here = host.config_lossy(&path).ok().flatten();
    here.is_some() && good.contains(&here.as_ref()) && readable(host, &path).unwrap_or(false)
}

/// The one rule for every pool that is written: it names the file only while PHP can load it. A site without the
/// check is better than one that answers nothing. [`look_after`] brings the name back.
pub fn pool(
    host: &impl Host,
    record: Option<&Record>,
    slug: &str,
    text: &str,
    next: Option<&SiteFile>,
) -> Result<String> {
    let [coming, installed] = record.map(texts).unwrap_or_default();
    let good = [next.map(|file| &file.contents), coming, installed];
    if names(text, slug) && !loads(host, slug, &good) {
        return Ok(uploads::without(text));
    }
    Ok(text.into())
}

/// The path of the file while the pool goes without it. A change of the site does not wait for what nobody can write.
pub fn left_out(files: &SiteFiles) -> Option<&str> {
    let php = files.php.as_ref()?;
    let file = php.uploads.as_ref()?;
    (!php.pool.contents.contains(&file.path)).then_some(&file.path)
}

/// The text that works while nobody can read the settings of the site.
pub fn last_good(host: &impl Host, record: &Record) -> Option<String> {
    let good = texts(record);
    let here = host.config_lossy(&uploads::file_path(&record.site.slug)).ok().flatten();
    let here = here.filter(|here| good.contains(&Some(here)));
    here.or_else(|| good[1].or(good[0]).cloned())
}

/// Before the files of a site are written. It stays also when they are not: PHP can have loaded the pool that
/// names it by then. The count takes away one that nobody loads.
pub fn place(host: &impl Host, slug: &str, file: &SiteFile, known: Option<&Record>) -> Result<()> {
    let path = &file.path;
    let [coming, installed] = known.map(texts).unwrap_or_default();
    let ours = known.filter(|_| coming.or(installed).is_some());
    ensure!(
        ours.is_some() || !host.exists(path)? || is_ours(host, path)?,
        "{path} is there already, and not from Sokmo. Move it away, then try again"
    );
    if loads(host, slug, &[Some(&file.contents), coming, installed]) {
        return Ok(());
    }
    let Some(record) = ours else {
        return host.install(path, Some(&file.contents));
    };
    if let Err(error) = put(host, record.site.id, path, &file.contents, false) {
        // It worked before, so the rest of the change goes on without it.
        say(path, &error);
    }
    Ok(())
}

fn is_ours(host: &impl Host, path: &str) -> Result<bool> {
    Ok(host.config_lossy(path)?.is_some_and(|text| uploads::is_ours(&text)))
}

fn say(path: &str, error: &anyhow::Error) {
    eprintln!("PHP does not look at uploaded files now, because of {path}: {error:#}");
}

/// `php ready`: the unit of the site asks this before PHP starts or reloads. It takes no lock, because whoever
/// starts PHP holds them. `false`: PHP must not reload now, because it would answer nothing.
pub fn ready(host: &impl Host, id: u64) -> Result<bool> {
    let Some(record) = glance(host, id)? else {
        return Ok(true);
    };
    // PHP reads both files right after this.
    say_failed(repair(host, &record, true));
    Ok(!ends_php(host, &record)?)
}

/// Whether the pool names a file that PHP cannot load.
fn ends_php(host: &impl Host, record: &Record) -> Result<bool> {
    let slug = &record.site.slug;
    Ok(is_named(host, slug)? && !loads(host, slug, &texts(record)))
}

/// Puts back the file when it is gone, another one, or one that PHP cannot load. When that fails, the pool loses
/// its name. For `loads_now` see [`put`].
fn repair(host: &impl Host, record: &Record, loads_now: bool) -> Result<()> {
    let slug = &record.site.slug;
    let path = uploads::file_path(slug);
    // During a change both are right.
    let known = texts(record);
    let error = match known[0].or(known[1]) {
        Some(text) => {
            // One that others could change counts as gone.
            if loads(host, slug, &known) {
                return Ok(());
            }
            match put(host, record.site.id, &path, text, loads_now) {
                Ok(()) => return Ok(()),
                Err(error) => error,
            }
        }
        None if is_named(host, slug)? => anyhow!("it is not from Sokmo"),
        None => return Ok(()),
    };
    // Every time, so that the log of each deploy has it.
    say(&path, &error);
    if is_named(host, slug)? {
        let pool = host.config_lossy(&pool_path(slug))?.unwrap_or_default();
        put(
            host,
            record.site.id,
            &pool_path(slug),
            &uploads::without(&pool),
            loads_now,
        )?;
    }
    Ok(())
}

/// The same for whoever goes on without it.
pub fn put_back(host: &impl Host, record: &Record) {
    say_failed(repair(host, record, false));
}

fn say_failed(repaired: Result<()>) {
    if let Err(error) = repaired {
        eprintln!("Cannot repair the check of uploaded files: {error:#}");
    }
}

/// Before a deploy, and before a command starts or reloads PHP. Nothing here stops one: it can be the way back, and
/// systemd looks once more before PHP reloads.
pub fn check(host: &impl Host, record: &Record) {
    put_back(host, record);
    if let Err(error) = reload_owed(host, record) {
        eprintln!("Cannot reload PHP: {error:#}");
    }
}

fn reload_owed(host: &impl Host, record: &Record) -> Result<()> {
    if owes_reload(host, record.site.id)? {
        change::reload(host, &record.site.target()?)?;
    }
    Ok(())
}

/// The reason why PHP did not reload, when it is this file. In one line, because the panel reads only the last one.
pub fn why(host: &impl Host, site: &SiteTarget, error: anyhow::Error) -> anyhow::Error {
    let record = glance(host, site.id).ok().flatten();
    if record.is_some_and(|record| ends_php(host, &record).unwrap_or(false)) {
        let error = format!("{error:#}").replace('\n', " ");
        return anyhow!("{} {}: {error}", uploads::UNUSABLE, uploads::file_path(site.slug()));
    }
    error
}

/// Takes the file away, unless somebody else wrote it. Nothing else removes it.
pub fn remove(host: &impl Host, record: &Record) -> Result<()> {
    let path = uploads::file_path(&record.site.slug);
    if host.exists(&path)? && (texts(record) != [None, None] || is_ours(host, &path)?) {
        host.install(&path, None)?;
    }
    Ok(())
}

/// Every five minutes: repairs the file, lets PHP load it again, and takes away what PHP does not load any more.
pub fn look_after(host: &impl Host, records: &[Record]) {
    for record in records.iter().filter(|record| record.site.php.is_some()) {
        if let Err(error) = look_after_one(host, record, records.len()) {
            eprintln!("The check of uploaded files of site {}: {error:#}", record.site.id);
        }
    }
}

fn look_after_one(host: &impl Host, known: &Record, sites: usize) -> Result<()> {
    let slug = &known.site.slug;
    let path = uploads::file_path(slug);
    let wanted = known.installed.get(&path);
    let right = match wanted {
        Some(_) => known.coming.is_empty() && loads(host, slug, &[wanted]) && is_named(host, slug)?,
        None => !host.exists(&path)?,
    };
    if right && !owes_reload(host, known.site.id)? {
        return Ok(());
    }
    // Whoever has it is changing the site, and brings the file itself.
    let Some(_own) = host::try_own_lock(host, known.site.id)? else {
        return Ok(());
    };
    let Some(record) = registry::one(host, known.site.id)? else {
        return Ok(());
    };
    // Of anything else the whole site has to follow.
    if host.exists(&registry::changing(record.site.id))? || !is_settled(&record) {
        return Ok(());
    }
    if record.installed.contains_key(&path) {
        // A failed reload can leave PHP using the damaged check even after the pool lost its name.
        let broken = owes_reload(host, record.site.id)? && !loads(host, slug, &texts(&record));
        repair(host, &record, false)?;
        if loads(host, slug, &texts(&record))
            && (!is_named(host, slug)? || !record.coming.is_empty())
            && !change::share_with(host, &record, sites, !broken && record.coming.is_empty())?
        {
            return Ok(());
        }
    }
    reload_owed(host, &record)?;
    if record.installed.contains_key(&path) {
        return Ok(());
    }
    let pool = host.owner(&pool_path(slug))?;
    let settled = i64::try_from(now()?.saturating_sub(OLD_PROCESSES))?;
    if record.coming.is_empty() && !is_named(host, slug)? && pool.is_none_or(|pool| pool.changed <= settled) {
        remove(host, &record)?;
    }
    Ok(())
}

/// Whether the app has a file of its own that PHP loads instead.
pub fn has_own(host: &impl Host, record: &Record, site: &SiteTarget) -> bool {
    let path = format!("{}/current/public/.user.ini", site.base_dir);
    let text = host.read_from_home(&path, record.uid, 64 * 1024);
    // PHP does not read one that it may not open.
    text.is_ok_and(|text| text.is_some_and(|text| uploads::has_own_file(&text)))
}

/// See [`Host::uploads`]. The folder belongs to the site, so anything can be there.
pub fn read(path: &Path, owner: u32) -> Result<Lines> {
    let mut lines = Lines::default();
    if let Some(file) = open(path)? {
        ensure!(file.metadata()?.uid() == owner, "Unsafe file {}", path.display());
        lines.read(file, Then::Locked)?;
    }
    Ok(lines)
}

/// `php keep`: the unit asks this after PHP ended, and then systemd takes the log away.
pub fn keep_last(host: &impl Host, id: u64) -> Result<()> {
    let until = Instant::now() + PATIENCE;
    let _lock = loop {
        if let Some(lock) = host::try_lock(host.lock_dir().join(LOCK))? {
            break lock;
        }
        ensure!(Instant::now() < until, "Another count goes on");
        std::thread::sleep(Duration::from_millis(100));
    };
    glance(host, id)?.map_or(Ok(()), |record| keep(host, &record, now()?))
}

/// Takes the lines of one site into its rows. The caller has the lock.
pub fn keep(host: &impl Host, record: &Record, now: u64) -> Result<()> {
    if record.site.php.is_none() {
        return Ok(());
    }
    let id = record.site.id;
    let lines = host.uploads(&uploads::log_path(&record.site.slug), record.uid)?;
    let mut kept = Kept::load(host, id)?;
    if !lines.text.is_empty() {
        let known = kept.counted.filter(|(size, sum)| {
            let text = lines.text.get(..*size);
            text.is_some_and(|text| checksum(text) == *sum)
        });
        let new = &lines.text[known.map_or(0, |(size, _)| size)..];
        if !new.is_empty() {
            kept.forget_old(now);
            kept.add_files(id, new, now);
            kept.counted = Some((lines.text.len(), checksum(&lines.text)));
            host.save(&rows_path(id), &serde_json::to_vec(&kept)?)?;
        }
    }
    // Only now, as with the lines of the web server.
    if lines.forget()? && kept.counted.take().is_some() {
        // Two visitors can send the same in one second, and the next lines are others.
        host.save(&rows_path(id), &serde_json::to_vec(&kept)?)?;
    }
    Ok(())
}

/// The same for the same text, in every run of this agent.
fn checksum(text: &[u8]) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    hasher.write(text);
    hasher.finish()
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Does {
    Refuse,
    WouldRefuse,
    Note,
    Passed,
    Error,
    Missing,
}

/// A line of `uploads.php`. The site's user can write there too, so nothing in it is taken as it is.
#[derive(Deserialize)]
struct Line {
    time: u64,
    does: Does,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    path: String,
    ext: Option<String>,
    #[serde(default)]
    size: u64,
    address: Option<IpAddr>,
    // The sums of a request. Only so many of its files have a line of their own.
    #[serde(default)]
    files: u64,
    #[serde(default)]
    refused: u64,
    #[serde(default)]
    would_refuse: u64,
    #[serde(default)]
    scripts: u64,
    #[serde(default)]
    unchecked: u64,
}

fn refusal(reason: &str) -> Option<Refusal> {
    Some(match reason {
        "script-name" => Refusal::Script,
        "code-in-picture" => Refusal::CodeInPicture,
        "no-picture" => Refusal::NoPicture,
        "server-settings" => Refusal::ServerFile,
        _ => return None,
    })
}

/// The library writes only endings that it knows.
fn ending(ext: &str) -> String {
    let plain = ext.len() <= 9 && ext.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    if plain { ext.into() } else { "other".into() }
}

/// Files of one hour. All but the refused ones reached the app.
#[derive(Default)]
struct Found {
    passed: u64,
    refused: u64,
    would_refuse: u64,
    scripts: u64,
    unchecked: u64,
}

impl Found {
    fn add(&mut self, line: &Line) {
        for (sum, more) in [
            (&mut self.passed, line.files),
            (&mut self.refused, line.refused),
            (&mut self.would_refuse, line.would_refuse),
            (&mut self.scripts, line.scripts),
            (&mut self.unchecked, line.unchecked),
        ] {
            *sum += more.min(MOST_IN_A_LINE);
        }
    }
}

/// What the lines of one hour say: the sums of the requests, and the files with a line of their own. The log can
/// be full before the sums of a request are in it.
#[derive(Default)]
struct Read {
    sums: Found,
    lines: Found,
    at_least: bool,
}

impl Kept {
    fn add_files(&mut self, site: u64, text: &[u8], now: u64) {
        let mut hours: BTreeMap<u64, Read> = BTreeMap::new();
        let mut requests = Vec::new();
        for line in text.split(|b| *b == b'\n') {
            let Ok(line) = serde_json::from_slice::<Line>(line) else {
                continue;
            };
            let at = moment(line.time, now);
            let found = hours.entry(at / HOUR * HOUR).or_default();
            match line.does {
                Does::Passed => found.sums.add(&line),
                Does::Note if line.reason == "opens-with-scripts" => found.lines.scripts += 1,
                Does::Note => {}
                Does::Error if line.ext.is_some() => found.lines.unchecked += 1,
                Does::Error | Does::Missing => found.at_least = true,
                Does::Refuse | Does::WouldRefuse => {
                    let (Some(why), Some(address)) = (refusal(&line.reason), line.address) else {
                        continue;
                    };
                    let Some(network) = visitor(address) else { continue };
                    match line.does {
                        Does::WouldRefuse => found.lines.would_refuse += 1,
                        _ => found.lines.refused += 1,
                    }
                    let path = shown_path(line.path.as_bytes());
                    let sent = line.path.split(['?', '#']).next().unwrap_or_default();
                    let never = path != sent;
                    self.files.push(RefusedFile {
                        at,
                        why,
                        says: ending(line.ext.as_deref().unwrap_or_default()),
                        size: line.size,
                        path: path.clone(),
                        address: network,
                        refused: Some(line.does == Does::Refuse),
                        never,
                    });
                    requests.push(Request {
                        site,
                        at,
                        check: Check::Uploads,
                        path,
                        address,
                    });
                }
            }
        }
        self.files.sort_by_key(|file| file.at);
        self.files.drain(..self.files.len().saturating_sub(MOST_FILES));
        self.add(requests, now);
        for (hour, found) in hours {
            let (sums, lines) = (found.sums, found.lines);
            let would_refuse = sums.would_refuse.max(lines.would_refuse);
            let refused = sums.refused.max(lines.refused) + would_refuse;
            // Those with a line are in already.
            let more = refused - lines.refused - lines.would_refuse;
            if more > 0 {
                let hour = self.hours.entry(hour).or_default();
                *hour.refused.entry(Check::Uploads).or_default() += more;
            }
            let passed = sums.passed.saturating_sub(would_refuse);
            let scripts = sums.scripts.max(lines.scripts).min(passed);
            let unchecked = sums.unchecked.max(lines.unchecked).min(passed - scripts);
            if passed == 0 && !found.at_least {
                continue;
            }
            let files = self.hours.entry(hour).or_default().files.get_or_insert_default();
            *files = Files {
                reached: files.reached + passed - scripts - unchecked,
                scripts: files.scripts + scripts,
                unchecked: files.unchecked + unchecked,
                at_least: files.at_least || found.at_least,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_798_190_460;

    fn add(kept: &mut Kept, lines: &[String]) {
        kept.add_files(1, lines.join("\n").as_bytes(), NOW);
    }

    fn line(does: &str, more: &str) -> String {
        format!(r#"{{"time":{NOW},"does":"{does}",{more}}}"#)
    }

    const REFUSED: &str = r#""reason":"script-name","path":"/profile","ext":"php","size":12,"address":"203.0.113.24""#;

    #[test]
    fn no_file_is_counted_twice() {
        let mut kept = Kept::default();
        // On: a refused file is not one of those that passed. Watch: it is.
        add(
            &mut kept,
            &[
                line("refuse", REFUSED),
                line(
                    "note",
                    r#""reason":"opens-with-scripts","path":"/profile","ext":"svg","size":9"#,
                ),
                line(
                    "note",
                    r#""reason":"script-inside-name","path":"/profile","ext":"jpg","size":9"#,
                ),
                line(
                    "error",
                    r#""reason":"passed-unchecked","path":"/profile","ext":"jpg","size":9"#,
                ),
                line("passed", r#""files":5"#),
            ],
        );
        add(
            &mut kept,
            &[line("would-refuse", REFUSED), line("passed", r#""files":3"#)],
        );
        let hour = &kept.hours[&(NOW / HOUR * HOUR)];
        assert_eq!(hour.refused[&Check::Uploads], 2);
        assert_eq!(hour.visitors[&Check::Uploads], 1);
        let files = hour.files.unwrap();
        // Sent: 6 and 3.
        assert_eq!((files.reached, files.scripts, files.unchecked), (5, 1, 1));
        assert!(!files.at_least);
        add(&mut kept, &[line("missing", r#""reason":"log-full""#)]);
        assert!(kept.hours[&(NOW / HOUR * HOUR)].files.unwrap().at_least);
    }

    #[test]
    fn what_the_sites_user_writes_there_does_no_harm() {
        let mut kept = Kept::default();
        let odd = r#""reason":"script-name","path":"/a\u0007?token=x","ext":"<b>","size":1,"address":"203.0.113.24""#;
        add(
            &mut kept,
            &[
                "no json".into(),
                line("refuse", r#""reason":"mine","address":"203.0.113.24""#),
                line("refuse", r#""reason":"script-name","address":"nobody""#),
                line("passed", &format!(r#""files":{}"#, u64::MAX)),
                line("explode", r#""files":1"#),
                line("refuse", odd),
            ],
        );
        assert_eq!(kept.files.len(), 1);
        assert_eq!(
            (kept.files[0].says.as_str(), kept.files[0].path.as_str()),
            ("other", "/a")
        );
        let hour = kept.hours.values().next().unwrap();
        assert_eq!(hour.files.unwrap().reached, MOST_IN_A_LINE);
        assert_eq!(hour.refused[&Check::Uploads], 1);
    }

    /// Only 20 lines of one request are written, and its last one has the sums.
    #[test]
    fn a_request_with_many_files_is_counted_whole() {
        let mut kept = Kept::default();
        let mut lines = vec![line("would-refuse", REFUSED); 20];
        lines.push(line(
            "passed",
            r#""files":50,"would_refuse":45,"scripts":3,"unchecked":1"#,
        ));
        add(&mut kept, &lines);
        let hour = kept.hours.values().next().unwrap();
        let files = hour.files.unwrap();
        assert_eq!(hour.refused[&Check::Uploads], 45);
        assert_eq!((files.reached, files.scripts, files.unchecked), (1, 3, 1));
        assert!(!files.at_least);
    }

    #[test]
    fn only_the_newest_files_stay_one_by_one() {
        let mut kept = Kept::default();
        let lines: Vec<_> = (0..50)
            .map(|n| line("refuse", &REFUSED.replace("12", &n.to_string())))
            .collect();
        add(&mut kept, &lines);
        let sizes: Vec<_> = kept.files.iter().map(|file| file.size).collect();
        assert_eq!(sizes, (30..50).collect::<Vec<_>>());
        assert_eq!(kept.hours.values().next().unwrap().refused[&Check::Uploads], 50);
        kept.forget_old(NOW + (SEEN_DAYS + 1) * DAY);
        assert_eq!(kept, Kept::default());
    }

    #[test]
    fn a_link_or_a_file_of_somebody_else_is_not_read() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (log, other) = (dir.path().join("uploads.log"), dir.path().join("other"));
        assert!(read(&log, 0)?.text.is_empty());
        fs::write(&other, "secret\n")?;
        let owner = fs::metadata(&other)?.uid();
        assert!(read(&other, owner + 1).is_err());
        std::os::unix::fs::symlink(&other, &log)?;
        let lines = read(&log, owner)?;
        lines.forget()?;
        assert!(lines.text.is_empty() && fs::read(&other)? == b"secret\n");
        fs::remove_file(&log)?;
        fs::write(&log, "one\n")?;
        let lines = read(&log, owner)?;
        assert_eq!(lines.text, b"one\n");
        lines.forget()?;
        assert_eq!(fs::metadata(&log)?.len(), 0);
        Ok(())
    }
}
