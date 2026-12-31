//! Running the plan and deciding which release to keep.
use super::deadline::Timings;
use super::*;

/// Runs a deploy, reporting each step to `observer`.
///
/// Nothing before the switch touches `current`, so a failure there leaves the live release serving. A
/// failure after the switch triggers diagnosis before any rollback.
pub async fn run_deploy<R, H, O>(plan: &DeployPlan, runner: &R, health: &H, observer: &mut O) -> DeployOutcome
where
    R: Runner + ?Sized,
    H: HealthChecker + ?Sized,
    O: Observer + ?Sized,
{
    deploy(plan, runner, health, observer, None, std::future::ready(true)).await
}

pub(super) async fn deploy(
    plan: &DeployPlan,
    runner: &(impl Runner + ?Sized),
    health: &(impl HealthChecker + ?Sized),
    observer: &mut (impl Observer + ?Sized),
    until: Option<Instant>,
    ready: impl Future<Output = bool>,
) -> DeployOutcome {
    let mut timings = Timings::default();
    let mut migrated = false;
    let mut remaining = plan.preparations.iter();
    while let Some(preparation) = remaining.next() {
        let planned = &preparation.planned;
        let mut watched = |event: StepEvent| {
            migrated |= ran_migrations(&event);
            timings.record(&event);
            observer.on_event(event);
        };
        let (run, full) = plan
            .scripts
            .before_switch(runner, &mut watched, preparation, until)
            .await;
        if planned.key == keys::DOWNLOAD
            && let Some(built_with) = built_with(&run.control)
        {
            observer.on_event(StepEvent::BuiltWith(built_with));
        }
        if let Err(mut reason) = run.result {
            if planned.key == keys::BEFORE_LIVE && migrated {
                // What a full disk says is whole sentences.
                let end = if full.is_some() { "" } else { "." };
                reason = format!("{reason}{end} {NOT_REVERSED}");
            }
            skip(
                observer,
                remaining
                    .map(|step| &step.planned)
                    .chain(plan.live.planned())
                    .chain(plan.after.iter().map(|step| &step.planned))
                    .chain([&plan.rollback.planned]),
                "An earlier step failed.",
            );
            return not_switched(planned.key, reason, server_or_unknown(full));
        }
    }

    if let Some(trial) = &plan.live.trial {
        let planned = &trial.planned;
        let mut timed = |event: StepEvent| {
            timings.record(&event);
            observer.on_event(event);
        };
        let folder = release_folder(&plan.release.sha, plan.release.build_id);
        let tried = Tried {
            folder: &folder,
            migrated,
            kept: false,
            until,
        };
        if let Err(refused) = plan.scripts.try_release(runner, &mut timed, trial, tried).await {
            step::finish(observer, planned, refused.started, &Err(refused.reason.clone()));
            skip(
                observer,
                plan.live
                    .actions()
                    .map(|action| action.planned())
                    .chain(plan.after.iter().map(|step| &step.planned)),
                "An earlier step failed.",
            );
            step::skip(
                observer,
                &plan.rollback.planned,
                "Nothing was switched, so there is nothing to take back.",
            );
            return refused.outcome(planned.key);
        }
    }

    if !ready.await {
        let reason = timings.reason(migrated, false, plan.options.health_timeout);
        refuse_switch(observer, &plan.live, &reason);
        skip(
            observer,
            plan.after
                .iter()
                .map(|step| &step.planned)
                .chain([&plan.rollback.planned]),
            "Nothing was switched.",
        );
        return DeployOutcome::Failed {
            step: keys::SWITCH,
            reason,
            live: LiveRelease::Unchanged,
            cause: Cause::Unknown,
        };
    }
    switch_release(plan, runner, health, observer, migrated).await
}

async fn switch_release(
    plan: &DeployPlan,
    runner: &(impl Runner + ?Sized),
    health: &(impl HealthChecker + ?Sized),
    observer: &mut (impl Observer + ?Sized),
    migrated: bool,
) -> DeployOutcome {
    let rollback_step = &plan.rollback.planned;
    let mut switched = Switched {
        since: switch_time(),
        previous: None,
        live: LiveRelease::New,
    };
    let mut out_of_reach = None;
    let mut remaining = plan.live.actions();
    while let Some(action) = remaining.next() {
        let planned = action.planned();
        let started = step::start(observer, planned);
        let mut answered = None;
        let result = match action {
            Action::HealthCheck(_) => {
                let mut check = health_check(plan.site(), &plan.options, runner, health, observer, planned).await;
                answered = check.answered(plan.site(), health).await;
                if check.result.is_ok() {
                    check.result = plan.keep(runner, observer, planned, switched.previous.as_deref()).await;
                }
                check.result
            }
            Action::Change(change) => {
                let run = step::run_command(runner, observer, planned, &change.step().command).await;
                match change {
                    Change::Switch(_) => {
                        switched.since = switched_at(&run.control).unwrap_or(switched.since);
                        switched.previous =
                            previous_release(&run.control, &release_folder(&plan.release.sha, plan.release.build_id));
                        switched.live = live_after_switch(&run);
                    }
                    Change::Restart(_) if run.result.is_err() => switched.live = LiveRelease::Unknown,
                    Change::Restart(_) | Change::Interrupt(_) => {}
                }
                run.result
            }
        };
        let result = result.map_err(|reason| match migrated {
            true => format!("{reason}. {NOT_REVERSED}"),
            false => reason,
        });
        let Err(reason) = &result else {
            step::finish(observer, planned, started, &result);
            continue;
        };
        let diagnosis = switched.diagnose(plan, runner, observer, planned, answered).await;
        step::finish(observer, planned, started, &result);
        let cause = match diagnosis {
            Diagnosis::Keep(problem) => {
                out_of_reach = Some((planned.key, reason.clone(), problem));
                continue;
            }
            Diagnosis::Failed(cause) => cause,
        };
        let failed = Failure {
            step: planned.key,
            reason: reason.clone(),
            cause,
            live: switched.live,
        };
        skip(
            observer,
            remaining
                .map(|action| action.planned())
                .chain(plan.after.iter().map(|step| &step.planned)),
            "An earlier step failed.",
        );
        return go_back(plan, runner, health, observer, switched.previous, failed).await;
    }

    if let Some(step) = &plan.after {
        // A failed command after going live never takes the release back.
        run_command_step(runner, observer, &step.planned, &step.command).await;
    }
    if let Some((step, reason, problem)) = out_of_reach {
        return kept_for_visitors(observer, rollback_step, step, &reason, problem);
    }
    step::skip(observer, rollback_step, "The new release is healthy.");
    DeployOutcome::Succeeded {
        sha: plan.release.sha.clone(),
        previous: switched.previous,
    }
}

struct Switched {
    since: u64,
    previous: Option<String>,
    live: LiveRelease,
}

enum Diagnosis {
    Keep(DomainProblem),
    Failed(Cause),
}

impl Switched {
    async fn diagnose(
        &self,
        plan: &DeployPlan,
        runner: &(impl Runner + ?Sized),
        observer: &mut (impl Observer + ?Sized),
        planned: &PlannedStep,
        answered: Option<Answered<'_>>,
    ) -> Diagnosis {
        if self.live == LiveRelease::Unchanged {
            return Diagnosis::Failed(Cause::Unknown);
        }
        let cause = plan
            .scripts
            .diagnose(runner, observer, planned, self.since, answered, false)
            .await;
        if let Cause::Domain(problem) = &cause
            && reach::stays_live(self.live, problem)
        {
            return match plan.keep(runner, observer, planned, self.previous.as_deref()).await {
                Ok(()) => Diagnosis::Keep(problem.clone()),
                Err(error) => {
                    step::say(observer, planned, error);
                    Diagnosis::Failed(Cause::Unknown)
                }
            };
        }
        Diagnosis::Failed(cause)
    }
}

fn kept_for_visitors(
    observer: &mut (impl Observer + ?Sized),
    rollback_step: &PlannedStep,
    step: &'static str,
    reason: &str,
    problem: DomainProblem,
) -> DeployOutcome {
    let Finding { message: said, action } = &problem.finding;
    let why = format!("This version works, but visitors do not reach it, so it stays live. {said}. {action}");
    step::skip(observer, rollback_step, &why);
    DeployOutcome::OutOfReach {
        step,
        reason: format!("Not rolled back: this version works, but visitors do not reach it. {said}. {reason}"),
        problem,
    }
}

fn live_after_switch(run: &step::StepRun) -> LiveRelease {
    if run.lost {
        return LiveRelease::Unknown;
    }
    if run.result.is_ok() || has_control(&run.control, "switched") {
        return LiveRelease::New;
    }
    if run.control.iter().any(|line| line.starts_with("previous=")) {
        LiveRelease::Unknown
    } else {
        LiveRelease::Unchanged
    }
}

struct Failure {
    step: &'static str,
    reason: String,
    cause: Cause,
    live: LiveRelease,
}

async fn go_back(
    plan: &DeployPlan,
    runner: &(impl Runner + ?Sized),
    health: &(impl HealthChecker + ?Sized),
    observer: &mut (impl Observer + ?Sized),
    previous: Option<String>,
    failed: Failure,
) -> DeployOutcome {
    let rollback_step = &plan.rollback.planned;
    let Failure {
        step,
        reason,
        cause,
        live: new_or_unknown,
    } = failed;
    if let Cause::Server(findings) = cause {
        let summary = messages(&findings);
        step::skip(
            observer,
            rollback_step,
            &format!("The server has a problem, not the release: {summary}"),
        );
        return DeployOutcome::ServerProblem {
            step,
            reason: format!("Not rolled back: the server has a problem. {summary}. {reason}"),
            findings,
            live: new_or_unknown,
        };
    }
    let Some(previous) = previous else {
        let why = match new_or_unknown {
            LiveRelease::Unchanged => "An earlier step failed.",
            LiveRelease::New => "There is no previous release to go back to.",
            LiveRelease::Unknown => "It is not known which release is live.",
        };
        step::skip(observer, rollback_step, why);
        return DeployOutcome::Failed {
            step,
            reason,
            live: new_or_unknown,
            cause,
        };
    };
    let started = step::start(observer, rollback_step);
    let mut restored_since = switch_time();
    let (rollback, switched_back) = match plan.rollback_command(&previous) {
        Ok(command) => {
            let run = step::run_command(runner, observer, rollback_step, &command).await;
            restored_since = switched_at(&run.control).unwrap_or(restored_since);
            (
                run.result,
                run.lost || has_control(&run.control, "switched") || has_control(&run.control, "restoring"),
            )
        }
        Err(error) => (Err(error.to_string()), false),
    };
    if let Err(error) = &rollback {
        step::finish(observer, rollback_step, started, &rollback);
        return DeployOutcome::Failed {
            step,
            reason: format!("{reason}. The rollback also failed: {error}"),
            cause,
            live: if switched_back {
                LiveRelease::Unknown
            } else {
                new_or_unknown
            },
        };
    }

    let options = DeployOptions {
        health_passes: 1,
        health_timeout: plan.options.restored_timeout(),
        ..plan.options.clone()
    };
    let restored = plan
        .scripts
        .check_restored(runner, health, observer, rollback_step, &options, restored_since)
        .await;
    let restored_healthy = restored.is_ok();
    let (reason, cause) = match restored {
        Err((failure, found)) => {
            step::finish(observer, rollback_step, started, &Err(failure.clone()));
            let reason = with_findings(format!("{failure}. Original failure: {reason}"), &found);
            (reason, telling(cause, found))
        }
        Ok(()) => {
            step::finish(observer, rollback_step, started, &Ok(()));
            (with_findings(reason, &cause), cause)
        }
    };
    DeployOutcome::RolledBack {
        step,
        reason,
        restored: previous,
        restored_healthy,
        cause,
    }
}

/// The cause to keep when the way back failed too. A finding hides the reason in the panel, and what went wrong first
/// says more than a public address that is silent now.
fn telling(first: Cause, way_back: Cause) -> Cause {
    if matches!(way_back, Cause::Public(_)) && first.findings().is_empty() {
        first
    } else {
        way_back
    }
}

fn server_or_unknown(finding: Option<Finding>) -> Cause {
    finding.map_or(Cause::Unknown, |finding| Cause::Server(vec![finding]))
}

/// Laravel says `Nothing to migrate.` when there was none.
fn ran_migrations(event: &StepEvent) -> bool {
    matches!(event, StepEvent::Output { key, line, .. }
        if *key == keys::MIGRATE && line.text.contains("Running migrations."))
}

const VISITORS_AWAY: &str = "The release from before is back, and visitors do not reach it either";
// Use the journal host's clock unless the switch was cut short.
fn switched_at(control: &[String]) -> Option<u64> {
    control
        .iter()
        .find_map(|line| line.strip_prefix("switched_at=")?.parse().ok())
}

pub(super) fn switch_time() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn messages(findings: &[Finding]) -> String {
    findings
        .iter()
        .map(|finding| finding.message.as_str())
        .collect::<Vec<_>>()
        .join(". ")
}

fn with_findings(reason: String, cause: &Cause) -> String {
    if cause.findings().is_empty() {
        reason
    } else {
        format!("{reason}. {}", messages(cause.findings()))
    }
}

fn has_control(control: &[String], message: &str) -> bool {
    control.iter().any(|line| line == message)
}

/// Puts a kept release back live: a trial if there is one, switch, restart, `schedule:interrupt`, health
/// check.
///
/// When the health check fails, `current` stays on the chosen release: the owner asked for it.
pub async fn run_rollback<R, H, O>(plan: &RollbackPlan, runner: &R, health: &H, observer: &mut O) -> RollbackOutcome
where
    R: Runner + ?Sized,
    H: HealthChecker + ?Sized,
    O: Observer + ?Sized,
{
    rollback(plan, runner, health, observer, std::future::ready(true)).await
}

pub(super) async fn rollback(
    plan: &RollbackPlan,
    runner: &(impl Runner + ?Sized),
    health: &(impl HealthChecker + ?Sized),
    observer: &mut (impl Observer + ?Sized),
    ready: impl Future<Output = bool>,
) -> RollbackOutcome {
    let mut timings = Timings::default();
    let health_step = &plan.live.health;
    let mut chosen = Chosen {
        switched: false,
        previous: None,
        since: switch_time(),
        failure: None,
    };
    if let Some(trial) = &plan.live.trial {
        let planned = &trial.planned;
        let mut timed = |event: StepEvent| {
            timings.record(&event);
            observer.on_event(event);
        };
        let tried = Tried {
            folder: &plan.folder,
            migrated: false,
            kept: true,
            until: None,
        };
        if let Err(refused) = plan.scripts.try_release(runner, &mut timed, trial, tried).await {
            step::finish(observer, planned, refused.started, &Err(refused.reason.clone()));
            skip(
                observer,
                plan.live.actions().map(|action| action.planned()),
                "An earlier step failed.",
            );
            return RollbackOutcome::Failed {
                step: planned.key,
                reason: refused.reason,
                switched: chosen.switched,
                interrupted: false,
                cause: refused.cause,
                restored_healthy: None,
            };
        }
    }
    if !ready.await {
        let reason = timings.reason(false, true, plan.options.health_timeout);
        refuse_switch(observer, &plan.live, &reason);
        return RollbackOutcome::Failed {
            step: keys::SWITCH,
            reason,
            switched: false,
            interrupted: false,
            cause: Cause::Unknown,
            restored_healthy: None,
        };
    }
    let mut remaining = plan.live.changes.iter();
    while let Some(change) = remaining.next() {
        let CommandStep { planned, command } = change.step();
        let run = run_command_step(runner, observer, planned, command).await;
        if matches!(change, Change::Switch(_)) {
            chosen.since = switched_at(&run.control).unwrap_or(chosen.since);
            chosen.switched = has_control(&run.control, "switched") || run.result.is_ok();
            chosen.previous = previous_release(&run.control, &plan.folder);
        }
        if let Err(reason) = run.result {
            // Without a restart, an answer of the app does not say which release it is.
            if matches!(change, Change::Switch(_)) || (matches!(change, Change::Restart(_)) && run.lost) {
                skip(
                    observer,
                    remaining.map(|change| &change.step().planned).chain([health_step]),
                    "An earlier step failed.",
                );
                return RollbackOutcome::Failed {
                    step: planned.key,
                    reason,
                    switched: chosen.switched,
                    interrupted: run.lost || run.control.iter().any(|line| line.starts_with("previous=")),
                    cause: Cause::Unknown,
                    restored_healthy: None,
                };
            }
            skip(
                observer,
                remaining.map(|change| &change.step().planned),
                "An earlier step failed.",
            );
            chosen.failure = Some((planned.key, reason));
            break;
        }
    }

    check_chosen(plan, runner, health, observer, health_step, chosen).await
}

struct Chosen {
    switched: bool,
    previous: Option<String>,
    since: u64,
    failure: Option<(&'static str, String)>,
}

async fn check_chosen(
    plan: &RollbackPlan,
    runner: &(impl Runner + ?Sized),
    health: &(impl HealthChecker + ?Sized),
    observer: &mut (impl Observer + ?Sized),
    health_step: &PlannedStep,
    chosen: Chosen,
) -> RollbackOutcome {
    let Chosen {
        switched,
        previous,
        since,
        failure,
    } = chosen;
    let planned = health_step;
    let started = step::start(observer, planned);
    let not_restarted = failure.as_ref().is_some_and(|(key, _)| *key == keys::RESTART);
    if let Err((reason, cause)) = plan
        .scripts
        .check_restored(runner, health, observer, planned, &plan.options, since)
        .await
    {
        step::finish(observer, planned, started, &Err(reason.clone()));
        if let Cause::Domain(problem) = &cause
            && failure.is_none()
            && reach::stays_live(LiveRelease::New, problem)
        {
            return RollbackOutcome::OutOfReach {
                step: planned.key,
                reason: format!(
                    "This version works, but visitors do not reach it. {}. {reason}",
                    problem.finding.message
                ),
                problem: problem.clone(),
            };
        }
        let (step, reason) = match failure {
            Some((key, earlier)) => (key, format!("{reason}. {earlier}")),
            None => (planned.key, reason),
        };
        return RollbackOutcome::Failed {
            step,
            reason: with_findings(reason, &cause),
            switched,
            interrupted: not_restarted,
            cause,
            restored_healthy: Some(false),
        };
    }
    if failure.is_none() {
        let prune = plan.scripts.prune_command(&plan.folder, previous.as_deref());
        prune_releases(&prune, runner, observer, planned).await;
    }
    if not_restarted {
        let line = "The app answers, but it did not restart, so this can be the release from before.";
        step::say(observer, planned, line.to_owned());
    }
    step::finish(observer, planned, started, &Ok(()));
    if let Some((step, reason)) = failure {
        return RollbackOutcome::Failed {
            step,
            reason,
            switched,
            interrupted: not_restarted,
            cause: Cause::Unknown,
            restored_healthy: (!not_restarted).then_some(true),
        };
    }
    RollbackOutcome::Succeeded {
        sha: plan.sha.clone(),
        previous,
    }
}

fn refuse_switch(observer: &mut (impl Observer + ?Sized), live: &ReleaseSteps, reason: &str) {
    for change in &live.changes {
        let planned = &change.step().planned;
        match change {
            Change::Switch(_) => {
                let started = step::start(observer, planned);
                step::finish(observer, planned, started, &Err(reason.to_owned()));
            }
            Change::Restart(_) | Change::Interrupt(_) => step::skip(observer, planned, "Nothing was switched."),
        }
    }
    step::skip(observer, &live.health, "Nothing was switched.");
}

fn skip<'a>(observer: &mut (impl Observer + ?Sized), steps: impl Iterator<Item = &'a PlannedStep>, why: &str) {
    for planned in steps {
        step::skip(observer, planned, why);
    }
}

/// Reads `previous=<folder>` from the switch step. Anything that is not a valid folder, or is the
/// release just deployed, means there is nothing to go back to.
fn previous_release(control: &[String], new_folder: &str) -> Option<String> {
    control
        .iter()
        .find_map(|line| line.strip_prefix("previous="))
        .filter(|folder| parse_release_folder(folder).is_ok() && *folder != new_folder)
        .map(str::to_owned)
}

/// Reads `built_with=<language> <version>` from the download step.
fn built_with(control: &[String]) -> Option<String> {
    control
        .iter()
        .find_map(|line| line.strip_prefix("built_with="))
        .and_then(parse_built_with)
        .map(str::to_owned)
}

impl Scripts {
    async fn check_restored(
        &self,
        runner: &(impl Runner + ?Sized),
        health: &(impl HealthChecker + ?Sized),
        observer: &mut (impl Observer + ?Sized),
        planned: &PlannedStep,
        options: &DeployOptions,
        since: u64,
    ) -> Result<(), (String, Cause)> {
        let check = health_check(&self.site, options, runner, health, observer, planned).await;
        let answered = check.answered(&self.site, health).await;
        if let Err(error) = check.result {
            let cause = self.diagnose(runner, observer, planned, since, answered, true).await;
            let said = match &cause {
                Cause::Domain(_) => VISITORS_AWAY,
                _ => RESTORED_FAILED,
            };
            return Err((format!("{said}. {error}"), cause));
        }
        step::say(observer, planned, "The previous release is up again.".into());
        Ok(())
    }

    async fn diagnose(
        &self,
        runner: &(impl Runner + ?Sized),
        observer: &mut (impl Observer + ?Sized),
        planned: &PlannedStep,
        since: u64,
        answered: Option<Answered<'_>>,
        restored: bool,
    ) -> Cause {
        let trial = planned.key == keys::TRY_RELEASE;
        let found = diagnosis::look(
            runner,
            &self.site,
            self.agent,
            self.root,
            self.postgres_here,
            since,
            trial,
        )
        .await;
        let looked = found.is_some();
        let mut cause = found.as_ref().map(diagnosis::classify).unwrap_or_else(|| {
            step::say(observer, planned, "Diagnosis unavailable.".into());
            Cause::Unknown
        });
        match answered {
            Some(Answered::Response(target, path, status)) => cause.add_health_response(target, path, status),
            Some(Answered::Refused) if cause == Cause::Unknown => cause = Cause::Public(None),
            Some(Answered::Domain(problem)) if cause == Cause::Unknown => {
                cause = Cause::Domain(DomainProblem {
                    nothing_found: looked,
                    ..problem
                });
            }
            _ => {}
        }
        if restored && let Cause::App(findings) = &mut cause {
            for finding in findings {
                finding.message = finding.message.replace("The new release", "The previous release");
            }
        }
        for finding in cause.findings() {
            step::say(observer, planned, finding.message.clone());
        }
        cause
    }

    /// Asks the release beside the live one, as a step that is still running when this fails.
    async fn try_release(
        &self,
        runner: &(impl Runner + ?Sized),
        observer: &mut (impl Observer + ?Sized),
        trial: &CommandStep,
        tried: Tried<'_>,
    ) -> Result<(), Refused> {
        let CommandStep { planned, command } = trial;
        let started = step::start(observer, planned);
        let refused = |reason, cause| Refused { started, reason, cause };
        let (run, answer) = step::run_command_answer(runner, observer, planned, command).await;
        let full = if tried.kept {
            None
        } else {
            self.full_disk(runner, planned, &run, false, tried.until).await
        };
        if let Err(reason) = run.result {
            let after = self.after_trial(runner, observer, planned, &tried, false).await;
            if tried.kept {
                // The check before the trial names missing extensions at its very end, for `missing`.
                step::say(observer, planned, format!("{after}."));
                return Err(refused(reason, Cause::Unknown));
            }
            return Err(refused(format!("{reason}. {after}"), server_or_unknown(full)));
        }
        let Ok(trial) = serde_json::from_str::<Trial>(&answer) else {
            let after = self.after_trial(runner, observer, planned, &tried, false).await;
            let reason = format!("The server gave no answer about the trial. {after}");
            return Err(refused(reason, Cause::Unknown));
        };
        if let Some(why) = trial.left_out() {
            step::skip(observer, planned, &why);
            return Ok(());
        }
        if let Trial::Asked { pages, .. } = &trial {
            for page in pages {
                step::say(observer, planned, format!("Beside the live site, {}", page.said()));
            }
        }
        let (Some(page), Trial::Asked { since, .. }) = (trial.failed(), &trial) else {
            step::finish(observer, planned, started, &Ok(()));
            return Ok(());
        };
        let answered = page
            .status
            .map(|status| Answered::Response(diagnosis::HealthTarget::App, &page.path, Some(status)));
        let cause = self
            .diagnose(runner, observer, planned, *since, answered, tried.kept)
            .await;
        // A kept release was good once, and a mark lets the next deploy delete it.
        let bad = !tried.kept && !matches!(cause, Cause::Server(_));
        let after = self.after_trial(runner, observer, planned, &tried, bad).await;
        Err(refused(
            format!("{}. {after}", with_findings(page.said(), &cause)),
            cause,
        ))
    }

    /// Marks a `bad` release, and says what the trial means for visitors.
    async fn after_trial(
        &self,
        runner: &(impl Runner + ?Sized),
        observer: &mut (impl Observer + ?Sized),
        planned: &PlannedStep,
        tried: &Tried<'_>,
        bad: bool,
    ) -> String {
        let command = self.after_trial_command(tried.folder, bad);
        let run = step::run_command(runner, observer, planned, &command).await;
        let mut after = if has_control(&run.control, "tried=live") {
            // `optimize` wrote into the folder that serves.
            "This is the live release, and its cached settings may have changed"
        } else if has_control(&run.control, "tried=other") {
            "Visitors did not see this"
        } else {
            "Nothing was switched"
        }
        .to_owned();
        if tried.migrated {
            after = format!("{after}. {NOT_REVERSED}");
        }
        after
    }
}
