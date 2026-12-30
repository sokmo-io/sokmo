use super::{AGENT_WAITS, CommandStep, Duration, ReleaseTask, Scripts, lock_releases};

use crate::Runner;
use crate::step::{self, NEXT_COMMAND, Observer, StepEvent, StepRun};

// Only the enclosing script chooses these codes. App output cannot name a different command.
struct Command {
    task: ReleaseTask,
    code: i32,
    name: &'static str,
    failure: &'static str,
}

const COMMANDS: [Command; 3] = [
    Command {
        task: ReleaseTask::Migrate,
        code: 81,
        name: "php artisan migrate",
        failure: "A migration of the new release failed.",
    },
    Command {
        task: ReleaseTask::Optimize,
        code: 82,
        name: "php artisan optimize",
        failure: "php artisan optimize failed. php artisan migrate ended well before it.",
    },
    Command {
        task: ReleaseTask::Link,
        code: 83,
        name: "php artisan storage:link",
        failure: "php artisan storage:link failed. php artisan migrate ended well before it.",
    },
];

/// Older steps only have the combined command.
pub fn migration_failure(command: &str) -> Option<&'static str> {
    COMMANDS
        .iter()
        .find(|item| item.name == command)
        .map(|item| item.failure)
}

impl Scripts {
    pub(super) async fn before_switch(
        &self,
        runner: &(impl Runner + ?Sized),
        observer: &mut (impl Observer + ?Sized),
        preparation: &CommandStep,
    ) -> StepRun {
        let CommandStep { planned: step, command } = preparation;
        if self.site.php.is_none() || step.key != super::keys::MIGRATE {
            return step::run_command_step(runner, observer, step, command).await;
        }
        let started = step::start(observer, step);
        let mut run = step::run_command(runner, observer, step, command).await;
        if let Some((code, detail)) = &run.failure
            && let Some(failed) = COMMANDS.iter().find(|item| item.code == *code)
        {
            observer.on_event(StepEvent::FailedCommand {
                position: step.position,
                command: failed.name,
            });
            run.result = Err(match detail {
                Some(detail) => format!("{} Error: {detail}", failed.failure),
                None => failed.failure.to_owned(),
            });
        }
        step::finish(observer, step, started, &run.result);
        run
    }

    pub(super) fn migrate_display(&self) -> String {
        match self.site.php {
            Some(version) => COMMANDS.map(|item| item.task.display(version)).join("; "),
            None => format!("./{} migrate --force", self.site.binary_name),
        }
    }

    /// How much longer the migrate step may take for what PHP sites also do in it.
    pub(super) fn after_migrate_time(&self) -> Duration {
        if self.site.php.is_some() {
            ReleaseTask::Optimize.limit() + ReleaseTask::Link.limit() + AGENT_WAITS
        } else {
            Duration::ZERO
        }
    }

    /// A migration can go on after its connection broke or its time was over. The program inherits the lock and
    /// keeps it until it ends, however that happens. `exec` lets the stop signal at the time limit reach it.
    pub(super) fn migrate(&self, folder: &str) -> String {
        if self.site.php.is_some() {
            let mut script = String::from("set -eu\n");
            for item in COMMANDS {
                script.push_str(&format!(
                    "echo '{NEXT_COMMAND}'\n{} || exit {}\n",
                    self.task(folder, item.task),
                    item.code
                ));
            }
            return script;
        }
        self.as_app(format!(
            r#"{header}complete "$folder" || fail "Release $folder was not downloaded completely."
{lock}cd "$rel"
exec "./$bin" migrate --force </dev/null
"#,
            header = self.header(folder),
            lock = lock_releases(5),
        ))
    }
}
