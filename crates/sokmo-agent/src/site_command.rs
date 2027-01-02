use super::*;

#[derive(Clone, Copy)]
pub(super) enum SiteCommand<'a> {
    Diagnose(&'a str, Option<&'a str>, bool),
    BadDiagnosis,
    Look(&'a str, &'a str, &'a str),
    Answer(&'a str, &'a str),
    Apply,
    Prepare(&'a str),
    Removal(&'a str),
    Owner(&'a str),
    Keys(&'a str),
    Ca(&'a str, DatabaseKind),
    Remove(&'a str, removal::When, bool),
    Sleep(&'a str),
    Wake(&'a str),
    Release(&'a str, &'a str, &'a str),
    Command(&'a str, &'a str),
    Try(&'a str, &'a str, &'a str),
    Unit(&'a str, Verb<'a>, &'a str),
    Journal(&'a str, &'a str, &'a str, &'a [&'a str]),
    Follow(&'a str, &'a str, &'a str, Option<&'a str>),
    // Even a bad suffix affects when we read stdin or take the site's lock.
    BadRemove(Option<&'a str>),
    BadFollow,
}

#[derive(Clone, Copy)]
pub(super) enum Verb<'a> {
    Start,
    Stop,
    Restart,
    Reload,
    Refresh,
    IsActive,
    Unknown(&'a str),
}

impl<'a> Verb<'a> {
    pub(super) fn read(verb: &'a str) -> Self {
        match verb {
            "start" => Self::Start,
            "stop" => Self::Stop,
            "restart" => Self::Restart,
            "reload" => Self::Reload,
            "refresh" => Self::Refresh,
            "is-active" => Self::IsActive,
            other => Self::Unknown(other),
        }
    }

    fn name(self) -> &'a str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
            Self::Reload => "reload",
            Self::Refresh => "refresh",
            Self::IsActive => "is-active",
            Self::Unknown(other) => other,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Preparation {
    None,
    Settle,
    Php,
}

/// The lock of the site, and those for all sites.
pub(super) type Locks = (Option<Lock>, (Lock, Lock));

use SiteCommand::*;

impl SiteCommand<'_> {
    pub(super) fn limit(self) -> Option<usize> {
        match self {
            Follow(..) | BadFollow => None,
            Remove(..) | BadRemove(..) => Some(REMOVAL_LIMIT),
            Diagnose(..) | BadDiagnosis | Look(..) | Answer(..) | Apply | Prepare(..) | Removal(..) | Owner(..)
            | Keys(..) | Ca(..) | Sleep(..) | Wake(..) | Release(..) | Command(..) | Try(..) | Unit(..)
            | Journal(..) => Some(LIMIT),
        }
    }

    pub(super) fn preparation(self) -> Preparation {
        match self {
            Release(..) | Command(..) | Try(..) => Preparation::Php,
            Unit(_, verb, kind) => match verb {
                Verb::IsActive => Preparation::None,
                Verb::Stop | Verb::Unknown(_) => Preparation::Settle,
                Verb::Start | Verb::Restart | Verb::Reload | Verb::Refresh => {
                    if matches!(kind, "web" | "all" | "environment") {
                        Preparation::Php
                    } else {
                        Preparation::Settle
                    }
                }
            },
            Diagnose(..) | BadDiagnosis | Look(..) | Answer(..) | Apply | Prepare(..) | Removal(..) | Owner(..)
            | Keys(..) | Ca(..) | Sleep(..) | Wake(..) | Remove(..) | Journal(..) | Follow(..) | BadRemove(..)
            | BadFollow => Preparation::None,
        }
    }

    fn needs_awake_site(self) -> bool {
        use laravel_php::ReleaseTask::{self, Check, Link, Optimize};

        match self {
            Release(_, _, task) => !matches!(ReleaseTask::parse(task), Some(Check | Optimize | Link)),
            Command(..) | Try(..) => true,
            _ => false,
        }
    }

    pub(super) fn locks(self, host: &impl Host, data: &[u8]) -> Result<Option<Locks>> {
        let id = match self {
            Diagnose(..) | BadDiagnosis | Look(..) | Answer(..) => return Ok(None),
            Apply => Some(serde_json::from_slice::<SiteSpec>(data)?.id),
            Unit(_, Verb::IsActive, _)
            | Removal(..)
            | Owner(..)
            | Keys(..)
            | Ca(..)
            | Journal(..)
            | Follow(..)
            | BadRemove(None)
            | BadFollow => None,
            Unit(id, Verb::Start | Verb::Stop | Verb::Restart | Verb::Reload | Verb::Refresh | Verb::Unknown(_), _)
            | Remove(id, ..)
            | Prepare(id)
            | Sleep(id)
            | Wake(id)
            | BadRemove(Some(id))
            | Release(id, ..)
            | Try(id, ..)
            | Command(id, _) => Some(id.parse()?),
        };
        let own = id.map(|id| host::own_lock(host, id)).transpose()?;
        Ok(Some((own, host::site_locks(host)?)))
    }

    pub(super) fn run(self, owner: Option<&str>) -> Result<()> {
        let data = match self.limit() {
            Some(limit) => input(io::stdin().lock(), limit)?,
            None => Vec::new(),
        };
        let Some((own, locks)) = self.locks(&System, &data)? else {
            ensure!(data.is_empty(), "Unexpected input");
            return self.inspect();
        };
        if let Removal(id) = self
            && data.is_empty()
        {
            return say(&registry::removal(&System, id.parse()?, owner)?);
        }
        private_dir("/var/lib/sokmo")?;
        ensure!(
            system::role(&System)? != sokmo_engine::provision::ProvisionRole::Database,
            "Database server operation required"
        );
        prepare_registry()?;
        self.on_site(&System, owner, &data, (own, locks))
    }

    pub(super) fn on_site(self, host: &impl Host, owner: Option<&str>, data: &[u8], (own, locks): Locks) -> Result<()> {
        let id = match self {
            Apply => {
                let spec: SiteSpec = serde_json::from_slice(data)?;
                let records = registry::for_apply(host, &spec)?;
                return apply_site(host, spec, &records, false, (own, locks));
            }
            Prepare(id) => return prepare(host, id.parse()?, owner, data, (own, locks)),
            Owner(id)
            | Keys(id)
            | Ca(id, _)
            | Remove(id, ..)
            | Sleep(id)
            | Wake(id)
            | Release(id, ..)
            | Try(id, ..)
            | Command(id, _)
            | Unit(id, ..)
            | Journal(id, ..)
            | Follow(id, ..) => id.parse()?,
            _ => bail!("Unknown operation"),
        };
        let records = match self {
            Remove(..) => registry::for_command(host, &["site", "remove"], id)?,
            Keys(..) => registry::for_command(host, &["site", "keys"], id)?,
            _ => registry::one(host, id)?.into_iter().collect(),
        };
        same_owner(host, &records, id, owner)?;
        if let Owner(_) = self {
            ensure!(owner.is_some() && data.is_empty(), "Name the owner");
            return Ok(());
        }
        if let Remove(_, when, with_database) = self {
            let drop = goes_too(with_database, data)?;
            if matches!(when, removal::When::Asleep) && !records.iter().any(|record| record.site.id == id) {
                return removal::after_record(host, &records, id, owner, with_database);
            }
            let databases = remove_site(host, &records, id, when, drop.as_deref(), Some((own, locks)))?;
            if !databases.is_empty() {
                say(&RemovedDatabases { databases })?;
            }
            return Ok(());
        }
        let preparation = self.preparation();
        if preparation != Preparation::None
            && let Some(record) = records.iter().find(|r| r.site.id == id)
        {
            if self.needs_awake_site() {
                record.require_awake()?;
            }
            change::settle(host, record)?;
            if preparation == Preparation::Php {
                protection::files::check(host, record);
            }
        }
        let (record, site, files, legacy) = registered(host, &records, id)?;
        if matches!(self, Sleep(_) | Wake(_)) {
            ensure!(data.is_empty(), "Unexpected input");
            ensure!(legacy.is_none(), "This site still uses cron. Set it up again first.");
        }
        match self {
            Sleep(_) => system::restart::sleep(host, record, &site, &files, locks),
            Wake(_) => system::restart::wake(host, record, &site, &files, locks),
            Release(_, folder, task) => {
                if !record.may_run() {
                    release::require_ready(host, &site, folder, task)?;
                }
                release_task(host, &site, &files, folder, Some(task), data, (own, locks))
            }
            Command(_, folder) => release_task(host, &site, &files, folder, None, data, (own, locks)),
            Try(_, folder, path) => {
                ensure!(data.is_empty(), "Unexpected input");
                trial(host, record, &site, &files, folder, path, locks)
            }
            Ca(_, kind) => install_ca(host, &site, kind, data),
            Keys(_) => site_keys(host, &records, &site, record.uid, serde_json::from_slice(data)?),
            Unit(_, verb, kind) => {
                ensure!(data.is_empty(), "Unexpected input");
                unit_command(host, record, &site, verb.name(), kind, locks)
            }
            Follow(_, kind, lines, cursor) => {
                let lines = lines.parse()?;
                // Under the locks: a removal takes the time of the site away.
                let source = journal_source(&site, record.uid, kind, registry::began(host, id)?)?;
                // It goes on for as long as someone watches, and nothing may wait for that.
                drop(locks);
                follow::follow(host, &mut io::stdout(), &source, lines, cursor)
            }
            Journal(_, kind, lines, options) => {
                ensure!(data.is_empty(), "Unexpected input");
                let source = journal_source(&site, record.uid, kind, registry::began(host, id)?)?;
                journal(host, &source, lines.parse()?, options)
            }
            _ => bail!("Unknown operation"),
        }
    }

    fn inspect(self) -> Result<()> {
        match self {
            BadDiagnosis => bail!("Expected --since <unix seconds> [--trial]"),
            Diagnose(id, since, trial) => {
                let since = since.map(str::parse).transpose()?;
                let id = id.parse()?;
                let report = diagnose(&System, registry::inspect(&System, id)?.as_slice(), id, since, trial)?;
                println!("{}", serde_json::to_string_pretty(&report)?);
                Ok(())
            }
            Look(id, path, since) => {
                let id = id.parse()?;
                let look = look::look(
                    &System,
                    registry::inspect(&System, id)?.as_slice(),
                    id,
                    path,
                    since.parse()?,
                )?;
                say(&look)
            }
            Answer(id, path) => {
                let id = id.parse()?;
                println!(
                    "{}",
                    look::health(&System, registry::inspect(&System, id)?.as_slice(), id, path)?
                );
                Ok(())
            }

            _ => bail!("Unknown operation"),
        }
    }
}

fn prepare(host: &impl Host, id: u64, owner: Option<&str>, data: &[u8], locks: Locks) -> Result<()> {
    let spec: SiteSpec = serde_json::from_slice(data)?;
    ensure!(
        spec.id == id && owner.is_none_or(|owner| owner == spec.owner),
        "These settings are for another site. Send the ones of site {id}."
    );
    let records = registry::for_apply(host, &spec)?;
    same_owner(host, &records, id, Some(&spec.owner))?;
    system::restart::may_prepare(host, &records, &spec)?;
    apply_site(host, spec, &records, true, locks)
}

fn release_task(
    host: &impl Host,
    site: &SiteTarget,
    files: &SiteFiles,
    folder: &str,
    task: Option<&str>,
    data: &[u8],
    locks: Locks,
) -> Result<()> {
    let (own, locks) = locks;
    let id = site.id;
    ensure!(data.is_empty() || task.is_none(), "Unexpected input");
    let command = match task {
        Some(task) => release::prepare(host, site, files, folder, task)?,
        None => Some(release::own_command(host, site, files, folder, data)?),
    };
    let Some(command) = command else {
        println!("The site has no release yet.");
        return Ok(());
    };
    let deploy = folder != sokmo_engine::agent::CURRENT;
    if deploy {
        let limit = task.map_or(release::OWN_LIMIT, release::limit);
        change::deploy_goes_on(host, id, limit + change::BETWEEN_COMMANDS)?;
    }
    // Migrations can take minutes, and nothing must wait for them.
    drop((own, locks));
    let code = host.stream("/usr/bin/systemd-run", &command, data)?;
    if deploy {
        let silent = if code == 0 {
            change::BETWEEN_COMMANDS
        } else {
            change::LAST_COMMAND
        };
        // What the task said matters more.
        let _ = change::deploy_goes_on(host, id, silent);
    }
    // No message of its own: the last line is the app's, which says what went wrong.
    std::process::exit(code);
}

fn trial(
    host: &impl Host,
    record: &Record,
    site: &SiteTarget,
    files: &SiteFiles,
    folder: &str,
    path: &str,
    locks: (Lock, Lock),
) -> Result<()> {
    let id = site.id;
    change::deploy_goes_on(host, id, change::trial::LONGEST + change::BETWEEN_COMMANDS)?;
    // The lock of this site stays, and the others go on.
    drop(locks);
    let pace = change::trial::Pace::default();
    let trial = change::trial::try_release(host, record, site, files, folder, &[path], &pace)
        .and_then(|trial| change::handover::before_switch(host, record, site, (folder, path), trial));
    let silent = match &trial {
        Ok(trial) if trial.failed().is_none() => change::BETWEEN_COMMANDS,
        _ => change::LAST_COMMAND,
    };
    let _ = change::deploy_goes_on(host, id, silent);
    say(&trial?)
}

fn install_ca(host: &impl Host, site: &SiteTarget, kind: DatabaseKind, data: &[u8]) -> Result<()> {
    ensure!(
        sokmo_engine::agent::valid_postgres_ca(std::str::from_utf8(data)?),
        "Invalid database CA"
    );
    host.run(
        "/usr/sbin/runuser",
        &[
            "-u",
            &site.user,
            "--",
            "/usr/bin/dash",
            "-c",
            sokmo_engine::agent::INSTALL_DATABASE_CA,
            "pg-ca",
            &site.base_dir,
            sokmo_engine::agent::database_ca_file(kind),
        ],
        data,
        &[0],
    )?;
    Ok(())
}
