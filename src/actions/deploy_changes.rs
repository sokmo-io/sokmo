//! What was new in a deploy: its commits, asked from GitHub once, and what people changed on the site
//! since the release before, from Sokmo's own records.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use laravel::db::{self, Json};
use laravel::model::row;
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::Value;
use sokmo_mcp::{EnvKey, EnvType};

use crate::actions::{
    browser_values, build_frontends, deployments, environments, php_extensions, php_settings, what_changed,
};
use crate::models::{
    ActorType, AuditLog, CommitSource, Deployment, DeploymentChange, DeploymentStep, FileCounts, GitHubApp, KeyChange,
    KeyFact, PhpChangeState, PhpFact, Release, SettingFacts, Site, SitePhpChange, StepStatus, newest_of,
};
use crate::services::github::GitHub;
use crate::services::github::compare::Comparison;

/// Shorter than the job's own limit, so what Sokmo knows by itself is kept in any case.
const GITHUB_TIME: Duration = Duration::from_secs(20);
const KEYS: usize = 60;
const ENTRIES: u64 = 300;
const PHP: u64 = 10;
const NAME: usize = 160;
const NAMES: usize = 100;

/// Keeps what was new in a deploy that went live. A second run changes nothing.
pub async fn note(github: &GitHub, deployment_id: u64) -> laravel::Result<()> {
    let Some(mut deployment) = Deployment::query()
        .filter(Deployment::site_id.is_in(Site::work_ids()))
        .find(deployment_id)
        .await?
    else {
        return Ok(());
    };
    if !deployment.has_worked()
        || DeploymentChange::query()
            .filter(DeploymentChange::deployment_id.eq(deployment.id))
            .exists()
            .await?
    {
        return Ok(());
    }
    deployment
        .load((Deployment::site, Deployment::release, Deployment::previous_release))
        .await?;
    let until = deployment.finished_at.unwrap_or(deployment.updated_at);
    let live_since = last_live(&deployment).await?.and_then(|last| last.finished_at);
    let settings = match live_since {
        Some(since) => settings(&deployment.site, since, until).await?,
        None => SettingFacts::default(),
    };
    let found = commits(github, &deployment).await?;
    DeploymentChange::upsert(
        [row!(DeploymentChange {
            deployment_id: deployment.id,
            source: found.source,
            total: i32::try_from(found.total).ok(),
            files: (found.source == CommitSource::Listed).then_some(Json(found.files)),
            commits: Json(found.commits),
            settings: Json(settings),
        })],
        [DeploymentChange::deployment_id],
        (DeploymentChange::updated_at,),
    )
    .await?;
    Ok(())
}

/// The deploy that last put a release live before this one.
async fn last_live(deployment: &Deployment) -> laravel::Result<Option<Deployment>> {
    newest_of(Deployment::query(), Deployment::site_id, deployment.site_id)
        .filter(Deployment::id.lt(deployment.id) & Deployment::worked())
        .first()
        .await
}

/// Whether an earlier deploy put a release live, or may have done so before it was cut off. A lost worker leaves a
/// failed step without a duration, and may have switched before it could say so.
pub async fn something_was_live(deployment: &Deployment) -> laravel::Result<bool> {
    let switched = db::raw!(
        "EXISTS (SELECT 1 FROM deployment_steps AS step
                 WHERE step.deployment_id = deployments.id
                   AND (step.key = 'switch' AND step.status IN ('running', 'ok', 'failed')
                        OR step.status = 'failed' AND step.duration_ms IS NULL))"
    );
    let live = newest_of(Deployment::query(), Deployment::site_id, deployment.site_id)
        .filter(Deployment::id.lt(deployment.id) & (Deployment::worked() | switched))
        .value(Deployment::id)
        .await?;
    Ok(live.is_some())
}

async fn commits(github: &GitHub, deployment: &Deployment) -> laravel::Result<Comparison> {
    let steps = deployment.steps().get().await?;
    let (site, release) = (&deployment.site, &deployment.release);
    let nothing = |source| Ok(Comparison::nothing(source));
    if deployments::is_rollback(&steps) {
        return nothing(CommitSource::Rollback);
    }
    let Some(before) = deployment.release_before() else {
        return nothing(CommitSource::First);
    };
    if before.sha == release.sha {
        return nothing(CommitSource::Same);
    }
    let app = GitHubApp::first_where(GitHubApp::team_id.eq(deployment.team_id)).await?;
    let Some(app) = app.filter(|app| release.github_installation_id.or(app.installation_id).is_some()) else {
        return nothing(CommitSource::NotGithub);
    };
    match tokio::time::timeout(GITHUB_TIME, github.compare(&app, site, before, release)).await {
        Ok(Ok(found)) => Ok(found),
        Ok(Err(error)) => {
            tracing::warn!(deployment_id = deployment.id, %error, "GitHub did not list the commits of a deploy");
            nothing(CommitSource::Missing)
        }
        Err(_) => {
            tracing::warn!(
                deployment_id = deployment.id,
                "GitHub took too long to list the commits of a deploy"
            );
            nothing(CommitSource::Missing)
        }
    }
}

/// What people changed on a site in a stretch of time, as far as it reached the server.
pub async fn settings(site: &Site, since: Timestamp, until: Timestamp) -> laravel::Result<SettingFacts> {
    let entries = AuditLog::query()
        .filter(AuditLog::team_id.eq(site.team_id))
        .filter(what_changed::entries_of(site).await?)
        .filter(AuditLog::action.is_in(["env.update", "set_env"]))
        .filter(AuditLog::created_at.gt(since) & AuditLog::created_at.le(until))
        .order_by(AuditLog::created_at.desc())
        .order_by(AuditLog::id.desc())
        .limit(ENTRIES)
        .get()
        .await?;
    let mut keys = keys(entries.iter().rev());
    keys.sort_by_key(|key| std::cmp::Reverse(key.at));
    let more_keys = keys.len().saturating_sub(KEYS);
    keys.truncate(KEYS);

    let changes = SitePhpChange::query()
        .filter(SitePhpChange::site_id.eq(site.id) & SitePhpChange::state.eq(PhpChangeState::Done))
        .filter(SitePhpChange::finished_at.gt(since) & SitePhpChange::finished_at.le(until))
        .order_by(SitePhpChange::id.desc())
        .limit(PHP)
        .get()
        .await?;
    Ok(SettingFacts {
        keys,
        more_keys,
        php: changes.iter().filter_map(php).collect(),
    })
}

/// Vite writes the values of names with this beginning into the JavaScript.
const FOR_THE_BROWSER: &str = "VITE_";

/// The keys for the browser that people changed after the live release was built, so its JavaScript has the
/// values from before. One that was removed, or is Secret or Config since then, has the type that it had.
pub async fn after_the_build(site: &Site) -> laravel::Result<Vec<EnvKey>> {
    // Two of them when nobody knows which is live. The older one says more.
    let mut built: Option<Timestamp> = None;
    let mut here = false;
    for release in deployments::perhaps_live(site).await? {
        let (made, by_the_server) = javascript_made(site, &release).await?;
        built = Some(built.map_or(made, |before| before.min(made)));
        here |= by_the_server;
    }
    let Some(built) = built else {
        return Ok(Vec::new());
    };
    // Only a build of the server fills in the other keys.
    let made_of = if here {
        browser_values::made_of(site)
    } else {
        BTreeMap::new()
    };
    let others: BTreeSet<&String> = made_of.values().flatten().collect();
    // Letters, digits and underscores alone mean themselves in a pattern.
    let plain = |name: &&&String| name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    let others = others.iter().filter(plain).map(|name| format!("|{name}\""));
    let for_the_browser = format!("\"({FOR_THE_BROWSER}{})", others.collect::<String>());
    let entries = AuditLog::query()
        .filter(AuditLog::team_id.eq(site.team_id))
        .filter(what_changed::entries_of(site).await?)
        .filter(AuditLog::action.eq("env.update") & AuditLog::created_at.gt(built))
        // Only an entry of a change has the kinds. A result of the worker and a restart have none. Without a limit: a
        // key that somebody changes often must not push out one that was removed.
        .filter(db::raw!("concat(meta->>'kinds', meta->>'types') ~ {for_the_browser}"))
        .order_by(AuditLog::created_at)
        .order_by(AuditLog::id)
        .pluck(AuditLog::meta)
        .await?;
    let mut changed = BTreeMap::new();
    let mut were_secret = BTreeSet::new();
    let mut retyped = BTreeSet::new();
    for meta in entries.into_iter().flatten() {
        for (name, what) in named(&meta) {
            if (name.starts_with(FOR_THE_BROWSER) || made_of.values().any(|others| others.contains(&name)))
                && let Some(what) = together(changed.remove(&name), what)
            {
                changed.insert(name, what);
            }
        }
        let names = |list: &str| {
            let names = meta[list].as_array().into_iter().flatten();
            names.filter_map(Value::as_str).map(str::to_owned).collect::<Vec<_>>()
        };
        were_secret.extend(names("removed_secrets"));
        for name in names("types") {
            // The second time, it is as it was.
            if !retyped.remove(&name) {
                retyped.insert(name);
            }
        }
    }
    let through = made_of
        .iter()
        .filter(|(_, others)| others.iter().any(|name| changed.contains_key(name)))
        .map(|(name, _)| name.clone());
    let now = environments::keys(site);
    // A value that became Secret can be in the live JavaScript. One that became Config is missing only where a build of
    // the server left it out. The keys that take them have the same value as before.
    let is_secret = |name: &String| {
        now.iter()
            .any(|entry| entry.key == *name && entry.kind == EnvType::Secret)
    };
    let other_type = retyped.iter().filter(|name| here || is_secret(name));
    let names: BTreeSet<String> = through
        .chain(
            changed
                .keys()
                .chain(other_type)
                .filter(|name| name.starts_with(FOR_THE_BROWSER))
                .cloned(),
        )
        .collect();
    Ok(names
        .into_iter()
        .map(|key| {
            let kind = match now.iter().find(|entry| entry.key == key) {
                Some(entry) if !retyped.contains(&key) => entry.kind,
                Some(entry) if entry.kind == EnvType::Config => EnvType::Secret,
                Some(_) => EnvType::Config,
                None if were_secret.contains(&key) => EnvType::Secret,
                None => EnvType::Config,
            };
            EnvKey { key, kind }
        })
        .collect())
}

/// When the JavaScript of a release was made, or a little later. GitHub can have built it long before Sokmo made the
/// release. A server that builds no frontend takes the files of the commit, which are as old as Sokmo's first release of
/// it. One that does has read the values when it began, and then the second answer is true.
async fn javascript_made(site: &Site, release: &Release) -> laravel::Result<(Timestamp, bool)> {
    if !release.built_here {
        return Ok((release.built_at.unwrap_or(release.created_at), false));
    }
    if let Some(sent) = build_frontends::made_at(release.id).await? {
        return Ok((sent, true));
    }
    let first: Option<Timestamp> = site
        .releases()
        .filter(Release::sha.eq(release.sha.as_str()))
        .order_by(Release::created_at)
        .value(Release::created_at)
        .await?;
    Ok((first.unwrap_or(release.created_at), false))
}

/// The keys that the server got, from the Diary's entries with the oldest first. The entry of a person
/// says what they changed, and the one of Sokmo says whether it arrived.
fn keys<'a>(entries: impl Iterator<Item = &'a AuditLog>) -> Vec<KeyFact> {
    let mut asked: Vec<KeyFact> = Vec::new();
    let mut arrived: Vec<KeyFact> = Vec::new();
    let mut last: Vec<String> = Vec::new();
    for entry in entries {
        let Some(meta) = &entry.meta else { continue };
        if entry.action == "set_env" {
            // An AI agent did what the entry before says a person did.
            for fact in asked.iter_mut().chain(&mut arrived) {
                if last.contains(&fact.name) {
                    fact.by.clone_from(&entry.actor_name);
                    fact.agent = true;
                }
            }
            last.clear();
        } else if entry.actor_type != ActorType::Sokmo {
            let named = named(meta);
            last = named.iter().map(|(name, _)| name.clone()).collect();
            for (name, what) in named {
                let before = asked.iter().position(|fact| fact.name == name);
                let before = before.map(|at| asked.remove(at).what);
                if let Some(what) = together(before, what) {
                    asked.push(KeyFact {
                        what,
                        name,
                        by: entry.actor_name.clone(),
                        agent: false,
                        at: entry.created_at,
                    });
                }
            }
        } else if entry.result == "succeeded" || meta["restarted"] == true {
            let reached = |fact: &KeyFact| {
                let keys = meta["keys"].as_array();
                keys.is_some_and(|keys| keys.iter().any(|key| key == fact.name.as_str()))
            };
            let (now, later) = asked.into_iter().partition(reached);
            asked = later;
            for fact in now {
                let before = arrived.iter().position(|old| old.name == fact.name);
                let before = before.map(|at| arrived.remove(at).what);
                if let Some(what) = together(before, fact.what) {
                    arrived.push(KeyFact { what, ..fact });
                }
            }
        }
    }
    arrived
}

/// Two changes of one key as one. `None` when it came and went again.
fn together(before: Option<KeyChange>, now: KeyChange) -> Option<KeyChange> {
    match (before, now) {
        (Some(KeyChange::New), KeyChange::Removed) => None,
        (Some(KeyChange::New), KeyChange::Changed | KeyChange::Set) => before,
        (Some(KeyChange::Removed), KeyChange::New) => Some(KeyChange::Changed),
        _ => Some(now),
    }
}

/// The keys of one entry. Older entries have only the names, and only the first eight.
fn named(meta: &Value) -> Vec<(String, KeyChange)> {
    if let Some(kinds) = meta["kinds"].as_object() {
        let what = |kind: &Value| serde_json::from_value(kind.clone()).ok();
        return kinds
            .iter()
            .filter_map(|(name, kind)| Some((name.clone(), what(kind)?)))
            .collect();
    }
    let what = if meta["removed"] == true {
        KeyChange::Removed
    } else {
        KeyChange::Set
    };
    let line = meta["key"].as_str().unwrap_or_default();
    line.split(" and ")
        .next()
        .unwrap_or_default()
        .split(", ")
        .filter(|name| !name.is_empty())
        .map(|name| (name.to_owned(), what))
        .collect()
}

fn php(change: &SitePhpChange) -> Option<PhpFact> {
    let what = if let (Some(from), Some(to)) = (&change.from_settings, &change.to_settings) {
        let changed = php_settings::changed(from.0, to.0);
        let mut what = changed.join(", ");
        if let Some(first) = what.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        what
    } else if let Some((came, went)) = change.extensions() {
        let parts = [("with", came), ("without", went)]
            .map(|(word, list)| (!list.is_empty()).then(|| format!("{word} {}", php_extensions::called(list))));
        let parts: Vec<String> = parts.into_iter().flatten().collect();
        if parts.is_empty() {
            return None;
        }
        format!("PHP {}", parts.join(" and "))
    } else {
        format!("PHP {} to {}", change.from_version, change.to_version)
    };
    (!what.is_empty()).then(|| PhpFact {
        what,
        by: change.actor.clone(),
        at: change.finished_at.unwrap_or(change.updated_at),
    })
}

/// The migrations that ran, as the output of the step says it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Migrations {
    pub names: Vec<String>,
    /// How many ran. More than the names when a part of a long output was not kept.
    pub count: usize,
}

impl Migrations {
    pub fn of(steps: &[DeploymentStep]) -> Self {
        let step = steps.iter().find(|step| step.key == "migrate");
        step.map(|step| Self::read(&step.output, step.status == StepStatus::Ok))
            .unwrap_or_default()
    }

    /// `ended`: the step came to its end. Without it, the last one named may not have run.
    fn read(output: &str, ended: bool) -> Self {
        let mut names: Vec<String> = Vec::new();
        let mut began = None;
        let mut said = 0;
        for line in output.lines() {
            let line = without_colours(line);
            let line = line.trim();
            // Laravel for Rust and for Go name a migration before it runs.
            if let Some(name) = line
                .strip_prefix("Migrating `")
                .and_then(|rest| rest.strip_suffix("`..."))
            {
                names.extend(began.replace(name.to_owned()));
            } else if let Some(count) = line
                .strip_suffix(" migrations ran.")
                .or_else(|| line.strip_suffix(" migration ran."))
            {
                said = count.parse().unwrap_or(0);
            } else if let Some(name) = laravel_php(line) {
                names.push(name.to_owned());
            }
        }
        names.extend(began.filter(|_| ended));
        names.retain(|name| plain(name));
        let count = names.len().max(said);
        names.truncate(NAMES);
        Self { names, count }
    }
}

/// "2026_01_01_000000_create_cards_table .... 12.34ms DONE". Other tasks print such lines too, so the
/// name must begin with a date, as Laravel names them.
fn laravel_php(line: &str) -> Option<&str> {
    let line = line.strip_suffix("DONE")?;
    let name = line.split([' ', '.']).next()?;
    let mut parts = name.split('_');
    let date = [4, 2, 2, 6].iter().all(|length| {
        let part = parts.next().unwrap_or_default();
        part.len() == *length && part.bytes().all(|b| b.is_ascii_digit())
    });
    (date && parts.next().is_some()).then_some(name)
}

fn plain(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= NAME
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn without_colours(line: &str) -> String {
    let mut clean = String::with_capacity(line.len());
    let mut letters = line.chars();
    while let Some(letter) = letters.next() {
        if letter == '\u{1b}' {
            letters.by_ref().find(char::is_ascii_alphabetic);
        } else {
            clean.push(letter);
        }
    }
    clean
}

/// What a rollback to a release takes away, and what it leaves as it is.
#[derive(Debug, Default, Serialize)]
pub struct GoingBack {
    /// The commits that go away. `None` when Sokmo has no list of all of them.
    pub commits: Option<usize>,
    pub titles: Vec<String>,
    /// The deploys that go away.
    pub deploys: usize,
    pub migrations: Migrations,
    pub keys: Vec<String>,
    pub more_keys: usize,
    pub php: Vec<String>,
}

impl GoingBack {
    const DEPLOYS: u64 = 30;
    const TITLES: usize = 3;

    pub async fn to(site: &Site, release_id: u64) -> laravel::Result<Self> {
        let good = Deployment::query()
            .filter(Deployment::site_id.eq(site.id) & Deployment::release_id.eq(release_id))
            .filter(Deployment::worked())
            .order_by(Deployment::id.desc())
            .first()
            .await?;
        let Some((good, since)) = good.and_then(|good| Some((good.id, good.finished_at?))) else {
            return Ok(Self::default());
        };
        let after: Vec<Deployment> = newest_of(Deployment::query(), Deployment::site_id, site.id)
            .filter(Deployment::id.gt(good))
            .limit(Self::DEPLOYS)
            .get()
            .await?;
        let mut back = Self::default();
        let ids: Vec<u64> = after.iter().map(|one| one.id).collect();
        // A failed deploy may have changed the database before it stopped.
        let steps = DeploymentStep::query()
            .filter(DeploymentStep::deployment_id.is_in(ids) & DeploymentStep::key.eq("migrate"))
            .order_by(DeploymentStep::id.desc())
            .get()
            .await?;
        for step in &steps {
            let ran = Migrations::read(&step.output, step.status == StepStatus::Ok);
            back.migrations.count += ran.count;
            back.migrations.names.extend(ran.names);
        }
        back.migrations.names.truncate(NAMES);

        let live: Vec<u64> = after.iter().filter(|one| one.has_worked()).map(|one| one.id).collect();
        back.deploys = live.len();
        let noted = DeploymentChange::query()
            .filter(DeploymentChange::deployment_id.is_in(live))
            .order_by(DeploymentChange::deployment_id.desc())
            .get()
            .await?;
        let listed = noted.iter().all(|one| one.source == CommitSource::Listed);
        if listed && !noted.is_empty() && noted.len() == back.deploys && after.len() < Self::DEPLOYS as usize {
            let total = noted.iter().filter_map(|one| usize::try_from(one.total?).ok()).sum();
            back.commits = Some(total);
            let titles = noted.iter().flat_map(|one| one.commits.iter());
            back.titles = titles.take(Self::TITLES).map(|one| one.title.clone()).collect();
        }

        let facts = settings(site, since, laravel::now().timestamp()).await?;
        back.keys = facts.keys.into_iter().map(|key| key.name).collect();
        back.more_keys = facts.more_keys;
        back.php = facts.php.into_iter().map(|fact| fact.what).collect();
        Ok(back)
    }
}

impl FileCounts {
    pub fn total(&self) -> usize {
        self.app + self.pages + self.tests + self.database
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(output: &str) -> Vec<String> {
        Migrations::read(output, true).names
    }

    #[test]
    fn migrations_of_laravel_for_php() {
        let output = "\n   INFO  Preparing database.  \n\n  Creating migration table .......... 8.11ms DONE\n\n   INFO  Running migrations.  \n\n  2026_12_20_101500_create_gift_cards_table \u{1b}[90m.......\u{1b}[39m 12.34ms \u{1b}[32;1mDONE\u{1b}[39;22m\n  2026_12_21_090000_add_a_very_long_name_that_leaves_no_room_for_dots 3ms DONE\n  2026_12_22_090000_drop_x ........ 3ms FAIL\n  config ........ 3ms DONE\n";
        assert_eq!(
            read(output),
            [
                "2026_12_20_101500_create_gift_cards_table",
                "2026_12_21_090000_add_a_very_long_name_that_leaves_no_room_for_dots"
            ]
        );
        assert_eq!(read("\n   INFO  Nothing to migrate.  \n"), [""; 0]);
    }

    #[test]
    fn migrations_of_laravel_for_rust_and_go() {
        let output = "Migrating `2026_12_20_101500_create_gift_cards`...\nMigrating `add_note`...\n2 migrations ran.\n";
        assert_eq!(read(output), ["2026_12_20_101500_create_gift_cards", "add_note"]);
        assert_eq!(read("No pending migrations found.\n"), [""; 0]);

        // The one that failed is not named, and neither is one with a name that no file has.
        let broken = "Migrating `one`...\nMigrating `two`...\nerror: no such table\n";
        assert_eq!(Migrations::read(broken, false).names, ["one"]);
        assert_eq!(read("Migrating `<b>x</b>`...\n1 migration ran.\n"), [""; 0]);
    }

    #[test]
    fn a_long_output_still_says_how_many_ran() {
        let found = Migrations::read("Migrating `last`...\n412 migrations ran.\n", true);
        assert_eq!((found.names.len(), found.count), (1, 412));
    }

    #[test]
    fn a_key_that_was_new_and_then_changed_is_new() {
        use KeyChange::{Changed, New, Removed, Set};
        assert_eq!(together(None, Set), Some(Set));
        assert_eq!(together(Some(New), Changed), Some(New));
        assert_eq!(together(Some(New), Removed), None);
        assert_eq!(together(Some(Changed), Removed), Some(Removed));
        assert_eq!(together(Some(Removed), New), Some(Changed));
    }
}
