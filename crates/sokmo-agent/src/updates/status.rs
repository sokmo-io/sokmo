//! The cached count and the answer to `updates status`.

use sokmo_engine::known::Known;

use super::*;

impl<H: Host> Updates<'_, H> {
    /// Counts again if packages or lists changed since. Keeps the old answer if a look is at work,
    /// which ends with its own count.
    pub(super) fn recount(&self, force: bool) -> Result<Option<State>> {
        let Some(_lock) = host::try_lock(&self.look_lock)? else {
            return self.state();
        };
        let Some(mut state) = self.state()? else {
            return Ok(None);
        };
        let basis = self.basis();
        if force || state.basis != basis || basis.is_empty() {
            state = self.count(state.sources, basis);
            self.save(&state)?;
        }
        Ok(Some(state))
    }

    pub(super) fn report(&self) -> Result<UpdatesStatus> {
        self.status(registry::inventory(self.host)?)
    }

    pub(super) fn after_restart(
        &self,
        inventory: registry::Inventory,
        restarted: &Result<usize>,
    ) -> Result<UpdatesStatus> {
        let mut status = self.status(inventory)?;
        status.php_sites_starting = restarted.as_ref().ok().copied();
        Ok(status)
    }

    pub(super) fn status(&self, inventory: registry::Inventory) -> Result<UpdatesStatus> {
        let state = self.recount(false)?.unwrap_or_default();
        let mut sources: Vec<UpdateSource> = state.sources.into_iter().map(|read| read.source).collect();
        // Someone can empty the folder between two looks. Then nothing waits, as far as apt knows.
        if !self.has_lists("", "_Packages") {
            for source in &mut sources {
                source.read_at = None;
                source.problem.get_or_insert(SourceProblem::Unreadable);
            }
        }
        Ok(UpdatesStatus {
            now: now()?,
            reboot_plan: crate::system::reboots::plan(self.host),
            php_sites_starting: None,
            sources: sources.into(),
            waiting: state.waiting.map(Known::from),
            agent_held: state.agent_held,
            old_files: self.old_files(&inventory)?.into(),
            record_errors: inventory.errors,
            changes: None,
        })
    }

    pub(super) fn count(&self, sources: Vec<Read>, basis: String) -> State {
        let holds = waiting::holds(self.host);
        let waiting = waiting::count(self.host, &holds)
            .inspect_err(|error| eprintln!("Cannot tell what waits: {error:#}"))
            .ok();
        State {
            sources,
            waiting,
            agent_held: holds.contains("sokmo-agent"),
            basis,
        }
    }

    /// Changes with each install and each new list.
    pub(super) fn basis(&self) -> String {
        [&self.dpkg, &self.lists]
            .map(|file| {
                let time = fs::metadata(file).and_then(|m| m.modified()).ok()?;
                Some(time.duration_since(UNIX_EPOCH).ok()?.as_nanos().to_string())
            })
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .map(|times| times.join(" "))
            .unwrap_or_default()
    }
}
