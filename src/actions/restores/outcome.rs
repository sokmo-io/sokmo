use super::*;

/// The job is over, and the server cannot say how it ended. The names and the marks of the databases tell it,
/// because each step changes them last and all at once. When they do not, nothing is forgotten and the next check
/// asks again.
/// `came` is whether the job can have been there at all.
pub(super) async fn without_record(
    ssh: &Connection,
    server: &Server,
    restore: &BackupRestore,
    came: bool,
) -> laravel::Result<bool> {
    let Seen { happened, unfinished } = seen(ssh, restore).await;
    // A step that ended well has no temporary database any more. After any other one only the server knows, also
    // when it knows nothing of the job.
    if restore.status.phase() == RestoreStatus::Restoring && happened != Happened::Yes && unfinished != Some(false) {
        restore_leftovers::note(restore).await?;
    }
    let name = &server.name;
    let sent = restore.sent_at.unwrap_or(restore.updated_at);
    let lost = if came {
        format!("{name} has lost its record of this job, so Sokmo does not know")
    } else {
        format!("{name} does not know this job, so Sokmo does not know")
    };
    let unchanged = if restore.status.without_previous() {
        "The restore did not change the site."
    } else {
        "The site's own database was only read."
    };
    let reason = match (happened, restore.status.phase()) {
        (Happened::Yes, _) => {
            Box::pin(settle(restore, End::Done(None))).await?;
            return Ok(false);
        }
        _ if restore.purpose.is_test() => format!("{lost} how it ended."),
        (Happened::No, _) if !came && unfinished != Some(true) => {
            format!("{name} does not know this job. It never started there.")
        }
        // PostgreSQL can still be at it after the job is gone.
        (seen, _) if seen == Happened::Working || sent > ago(SWITCHES_WITHIN_HOURS.hours()) => {
            let note = format!("{lost} yet how it ended. Sokmo keeps asking.");
            return wait_with(restore, note, None).await;
        }
        (Happened::ByAnother(other), RestoreStatus::Switching | RestoreStatus::Returning) => {
            let note = format!(
                "{lost} which database the site uses. There is a database {other} on {name}, and this step did not \
                 give it that name."
            );
            return wait_with(restore, note, Some(laravel::now().timestamp())).await;
        }
        (Happened::Unknown, RestoreStatus::Switching) if restore.status == RestoreStatus::Promoting => {
            let note = format!("{lost} whether the site uses the restored database. Check PostgreSQL on {name}.");
            return wait_with(restore, note, Some(laravel::now().timestamp())).await;
        }
        (Happened::Unknown, RestoreStatus::Switching | RestoreStatus::Returning) => {
            let new = match (restore.status, &restore.kept_name) {
                (RestoreStatus::Switching, Some(kept)) => kept,
                _ => &restore.restored_name,
            };
            let note = format!(
                "{lost} which database the site uses. When there is a database {new} on {name}, the two changed \
                 their names."
            );
            return wait_with(restore, note, Some(laravel::now().timestamp())).await;
        }
        (_, RestoreStatus::Switching) if restore.status == RestoreStatus::Promoting => {
            format!("The restored database on {name} still has its original name. Try switching again.")
        }
        (_, RestoreStatus::Switching | RestoreStatus::Returning) => {
            format!("The databases on {name} have kept their names, so nothing was changed. Try again.")
        }
        (Happened::No, RestoreStatus::Removing) => format!("The copy is still on {name}. Remove it again."),
        (_, RestoreStatus::Removing) => format!("{lost} whether the copy was removed. Remove it again."),
        (Happened::No, _) => format!("The restore on {name} did not get to its end. Nothing was changed. Try again."),
        (Happened::ByAnother(other), _) => {
            let note = format!(
                "{lost} how it ended. {unchanged} There is a database {other} on {name}, and \
                 this restore did not make it. Stop leaves it there."
            );
            return wait_with(restore, note, Some(laravel::now().timestamp())).await;
        }
        _ => {
            let note = format!(
                "{lost} how it ended. {unchanged} A database {} may be on {name}. Stop \
                 removes it.",
                restore.restored_name
            );
            return wait_with(restore, note, Some(laravel::now().timestamp())).await;
        }
    };
    Box::pin(settle(restore, End::Failed(reason.into()))).await?;
    Ok(false)
}

/// The next check asks again. `unsure` is the time when nothing works on it any more.
pub(super) async fn wait_with(
    restore: &BackupRestore,
    note: String,
    unsure: Option<Timestamp>,
) -> laravel::Result<bool> {
    let unsure_since = restore.unsure_since.or(unsure);
    if restore.error.as_ref() != Some(&note) || restore.unsure_since != unsure_since {
        update!(still(restore) { error: Some(note), unsure_since }).await?;
    }
    Ok(false)
}

/// Whether the current step of a restore happened, by the names and the marks of the databases.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Happened {
    Yes,
    /// Every database has the name from before.
    No,
    /// PostgreSQL still works on it.
    Working,
    /// A database has one of these names, and it is not the one that this restore gave it to.
    ByAnother(String),
    /// Nobody can say it.
    Unknown,
}

/// The site and the job that a copy has as its mark, or that it has none of this site.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Mark {
    Job(String),
    Another,
}

/// The databases of a site beside its own, by name.
struct Beside {
    promoted: Option<bool>,
    copies: Vec<(String, Mark)>,
    working: bool,
    /// See [`Seen::unfinished`].
    unfinished: Option<bool>,
}

/// What a server says about a job that it has no record of.
struct Seen {
    happened: Happened,
    /// Whether something of the job is still there that is no finished copy, or works. `None`: nobody said it.
    unfinished: Option<bool>,
}

/// Asks the agent, on both kinds of servers. Before 0.17.0 the login of the site reads the same, which works
/// without its password only on the site's own server.
async fn beside(ssh: &Connection, site: &Site, restore: &BackupRestore, names: &[&str]) -> Option<Beside> {
    let server = Server::query().find(restore.server_id?).await.ok()??;
    if database_copies::known_to(&server) {
        let job = restore.job_id.map(|job| job.to_string());
        let found = database_copies::ask(ssh, site, job)
            .await
            .inspect_err(|error| tracing::warn!(restore_id = restore.id, %error, "could not ask for copies"))
            .ok()?;
        let copies = if restore.status == RestoreStatus::Promoting {
            found.copies.unwrap_or_default()
        } else {
            found
                .copies
                .filter(|_| found.live || restore.status.without_previous())?
        };
        let ours = copies.into_iter().map(|copy| (copy.name, Mark::Job(copy.job)));
        let others = found.unmarked.into_iter().map(|name| (name, Mark::Another));
        let left = restore
            .job_id
            .is_some_and(|job| found.unfinished.contains(&job.to_string()));
        return Some(Beside {
            // The proof outlives the database that it speaks of.
            promoted: found.promoted.filter(|proved| !proved || found.live),
            copies: ours.chain(others).collect(),
            working: found.working,
            unfinished: Some(left || found.working),
        });
    }
    if site.database_server_id.is_some() || restore.status.without_previous() {
        return None;
    }
    let target = site.target().ok()?;
    let mut asked = vec![target.database.as_str()];
    asked.extend(names);
    let command = crate::services::site_data::names(&target, ssh.agent(), &asked);
    let answer = commands::capture_data(&*ssh.runner, &command).await.ok()?;
    let ours = format!("sokmo:{}:", site.public_id);
    let mut live = false;
    let mut copies = Vec::new();
    for line in &answer.lines {
        let (name, comment) = line.trim().split_once('|').unwrap_or((line.trim(), ""));
        live |= name == target.database;
        let mark = match comment.strip_prefix(&ours) {
            Some(job) => Mark::Job(job.to_owned()),
            None => Mark::Another,
        };
        copies.push((name.to_owned(), mark));
    }
    (answer.succeeded && live).then_some(Beside {
        promoted: None,
        copies,
        working: false,
        unfinished: None,
    })
}

pub(super) async fn happened(ssh: &Connection, restore: &BackupRestore) -> Happened {
    seen(ssh, restore).await.happened
}

async fn seen(ssh: &Connection, restore: &BackupRestore) -> Seen {
    Box::pin(look(ssh, restore)).await.unwrap_or(Seen {
        happened: Happened::Unknown,
        unfinished: None,
    })
}

async fn look(ssh: &Connection, restore: &BackupRestore) -> Option<Seen> {
    let site = Site::query().find(restore.site_id?).await.ok()??;
    // A test keeps no copy that could say it.
    if restore.purpose.is_test() || site.database_program() != DatabaseKind::Postgresql {
        return None;
    }
    let (restored, kept) = (restore.restored_name.as_str(), restore.kept_name.as_deref());
    let (comes, goes) = match restore.status {
        RestoreStatus::Restoring | RestoreStatus::Recovering => (Some(restored), None),
        RestoreStatus::Promoting => (None, Some(restored)),
        RestoreStatus::Switching => (Some(kept?), Some(restored)),
        RestoreStatus::Returning => (Some(restored), Some(kept?)),
        RestoreStatus::Removing | RestoreStatus::Discarding => (None, Some(restore.copy())),
        _ => return None,
    };
    let names: Vec<&str> = comes.into_iter().chain(goes).collect();
    if !names.iter().all(|name| is_copy_name(name, &restore.database_name)) {
        return None;
    }
    if restore.status == RestoreStatus::Promoting
        && (restore.job_id.is_none() || site.database_name() != restore.database_name)
    {
        return None;
    }
    let beside = beside(ssh, &site, restore, &names).await?;
    let happened = if restore.status == RestoreStatus::Promoting {
        promoted(restore, &beside)?
    } else {
        compare(restore, &beside, comes, goes)?
    };
    Some(Seen {
        happened,
        unfinished: beside.unfinished,
    })
}

fn promoted(restore: &BackupRestore, beside: &Beside) -> Option<Happened> {
    if beside.working {
        return Some(Happened::Working);
    }
    if beside.promoted? {
        return Some(Happened::Yes);
    }
    let made = Mark::Job(restore.copy_job?.to_string());
    beside
        .copies
        .iter()
        .any(|(name, mark)| name == &restore.restored_name && *mark == made)
        .then_some(Happened::No)
}

pub(super) fn promotion_answer(status: &JobStatus, job: &str) -> bool {
    status.id == job && status.kind == sokmo_engine::job::JobKind::SwitchDatabase
}

/// `comes` is the name of the database that this step makes, and `goes` the one that it takes away.
fn compare(restore: &BackupRestore, beside: &Beside, comes: Option<&str>, goes: Option<&str>) -> Option<Happened> {
    if beside.working {
        return Some(Happened::Working);
    }
    let mark = |name: &str| {
        beside
            .copies
            .iter()
            .find(|(copy, _)| copy == name)
            .map(|(_, mark)| mark)
    };
    // This job writes its number together with the name.
    let made = Mark::Job(restore.job_id?.to_string());
    if let Some(name) = comes
        && mark(name).is_some_and(|mark| *mark != made)
    {
        return Some(Happened::ByAnother(name.to_owned()));
    }
    if let Some(name) = goes
        && mark(name) == Some(&Mark::Another)
    {
        return Some(Happened::ByAnother(name.to_owned()));
    }
    let has = |name: &str| mark(name).is_some();
    Some(if comes.is_none_or(has) && !goes.is_some_and(has) {
        Happened::Yes
    } else if !comes.is_some_and(has) && goes.is_none_or(has) {
        Happened::No
    } else {
        Happened::Unknown
    })
}
