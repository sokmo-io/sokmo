//! Trying the new database address on one site and putting the old one back.

use super::*;

/// What became of a site.
enum End {
    Done,
    Left(String),
    /// Its address from before is back, and the run stops here.
    Kept {
        reason: String,
        alarm: bool,
        /// Whether the server said that the app has it.
        in_use: bool,
    },
    /// Somebody changed its `.env` on the server before the way back. Nobody knows what is right, so the run
    /// stops here too.
    Changed(String),
}

/// What the server said to a command. A connection that broke is not a "no".
enum Answer {
    Yes,
    No,
    Nothing,
}

/// How Sokmo can know whether the app answers.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asks {
    /// On its own server, and then at the public address.
    App,
    /// Only at the public address, which leads to this server.
    Public,
    /// Another server can answer at the public address, and the agent is too old to ask the app.
    Nobody,
}

/// A site on its server, ready for commands.
struct Place {
    app: Connection,
    target: SiteTarget,
    asks: Asks,
}

/// What the app says after a restart.
enum Seen {
    Up,
    /// Where it did not answer with 200.
    Down(&'static str),
    /// The connection to its server broke.
    NoAnswer,
    /// See [`Asks::Nobody`].
    Unknown,
}

/// Why a site is not tried.
enum Not {
    Now(String),
    AtAll(String),
}

/// Why the new address does not stay.
enum Failed {
    /// Nothing was written.
    Before(Not),
    /// Something was written.
    Back(String),
    /// Nobody knows what the server did, or still does.
    NoAnswer,
    /// Another worker has the run.
    Lost,
}

impl Run {
    /// One site, from the look at it to its new address or back.
    pub(super) async fn change(
        &self,
        remote: &dyn Remote,
        dns: &dyn dns::Resolver,
        options: &DeployOptions,
        held: &Held,
    ) -> laravel::Result<After> {
        let reached = Box::pin(self.reach(remote, dns, &held.site)).await;
        let place = match reached {
            Ok(reached) => reached,
            Err(reason) => {
                self.set_down(held).await?;
                return Ok(After::Wait(reason));
            }
        };
        let opened = match Box::pin(self.look(remote, held, &place)).await {
            Ok(opened) => opened,
            Err(not) => return self.not_tried(held, not).await,
        };
        self.goes_on().await?;
        let tried = Box::pin(self.try_new(remote, options, held, &place, opened)).await;
        let lost = matches!(tried, Err(Failed::NoAnswer));
        let reason = match tried {
            Ok(()) => return self.end(held, End::Done).await,
            Err(Failed::Before(not)) => return self.not_tried(held, not).await,
            Err(Failed::Lost) => return Ok(After::Wait(String::new())),
            Err(Failed::Back(reason)) => reason,
            Err(Failed::NoAnswer) => NO_ANSWER.into(),
        };
        // Saved first, so that the page says it and a later worker knows why.
        self.turn_back(held, &reason, lost).await?;
        Box::pin(self.put_back(remote, dns, options, held, &reason)).await
    }

    async fn not_tried(&self, held: &Held, not: Not) -> laravel::Result<After> {
        match not {
            Not::AtAll(reason) => self.end(held, End::Left(reason)).await,
            Not::Now(reason) => {
                self.set_down(held).await?;
                Ok(After::Wait(reason))
            }
        }
    }

    /// For an error from before anything was written.
    fn unread(&self, error: &laravel::Error) -> Not {
        if error.is::<environments::NoAnswer>() {
            return Not::Now(self.away());
        }
        if error.is::<environments::EnvNotKnown>() {
            return Not::AtAll(NOT_OURS.into());
        }
        let said = environments::told(error);
        Not::AtAll(said.unwrap_or_else(|| "Sokmo could not read the environment on the server.".into()))
    }

    fn away(&self) -> String {
        format!(
            "Sokmo could not connect to {}. It tries again by itself.",
            self.server.name
        )
    }

    async fn reach(&self, remote: &dyn Remote, dns: &dyn dns::Resolver, site: &Site) -> Result<Place, String> {
        let away = || self.away();
        let mut server = Server::find_or_fail(self.server.id).await.map_err(|_| away())?;
        if let Some(reason) = refusal(&server) {
            return Err(reason);
        }
        let app = remote.connect(&server).await.map_err(|_| away())?;
        let version = match Box::pin(agent_updates::keep_current_now(&app, &mut server, ENVIRONMENT_AGENT)).await {
            Ok(Some(version)) if version >= ENVIRONMENT_AGENT => version,
            _ => return Err(server.newer_agent().unwrap_or_else(away)),
        };
        Box::pin(agent_updates::ready_for(&app, &mut server, site)).await?;
        let app = app.of_site(Some(version), site);
        let target = site
            .target()
            .map_err(|_| format!("The settings of {} are not complete.", site.name))?;
        let asks = if version >= SITE_ANSWER_AGENT {
            Asks::App
        } else {
            let found = dns::status(dns, &site.domain, &server.public_addresses()).await;
            if found.is_ok_and(|found| found.status == "matches") {
                Asks::Public
            } else {
                Asks::Nobody
            }
        };
        Ok(Place { app, target, asks })
    }

    /// Asks the app on its own server, until it answered with 200 often enough in a row or the time is over.
    async fn answers_here(&self, place: &Place, options: &DeployOptions) -> Answer {
        let Ok(command) = site_answer(place.target.id, &place.target.health_path) else {
            return Answer::No;
        };
        let started = std::time::Instant::now();
        let mut in_a_row = 0;
        loop {
            let answer = match commands::capture(&*place.app.runner, &command).await {
                Ok(out) if out.disconnected => Answer::Nothing,
                Ok(out) if out.succeeded && out.last_line().trim() == "200" => Answer::Yes,
                Ok(_) => Answer::No,
                Err(_) => Answer::Nothing,
            };
            if matches!(answer, Answer::Yes) {
                in_a_row += 1;
                if in_a_row >= options.health_passes {
                    return answer;
                }
            } else {
                in_a_row = 0;
                if started.elapsed() >= options.health_timeout {
                    return answer;
                }
            }
            tokio::time::sleep(options.health_interval).await;
        }
    }

    /// After a restart, as after a deploy.
    async fn answers(&self, remote: &dyn Remote, options: &DeployOptions, place: &Place) -> Seen {
        match place.asks {
            Asks::App => match self.answers_here(place, options).await {
                Answer::Yes => {}
                Answer::No => return Seen::Down(" on this server"),
                Answer::Nothing => return Seen::NoAnswer,
            },
            Asks::Public => {}
            Asks::Nobody => return Seen::Unknown,
        }
        if is_up(
            health::wait_for_app(&place.target, &*remote.health(), options)
                .await
                .result,
        ) {
            Seen::Up
        } else {
            Seen::Down("")
        }
    }

    /// Everything that can be known before something changes. Returns whether the app can say by itself that it
    /// reaches its database.
    async fn look(&self, remote: &dyn Remote, held: &Held, place: &Place) -> Result<bool, Not> {
        let Place { app, target, asks } = place;
        let not = |reason: &str| Not::AtAll(reason.to_owned());
        let now = || Not::Now(self.away());
        let mut site = held.site.clone();
        environments::take_app_key(app, &mut site)
            .await
            .map_err(|error| self.unread(&error))?;
        let down = |place: &str| {
            let path = &site.health_path;
            Not::AtAll(format!("{path} did not answer with 200{place} before the change."))
        };
        let once = DeployOptions {
            health_timeout: Duration::ZERO,
            health_passes: 1,
            ..DeployOptions::default()
        };
        match asks {
            Asks::App => match self.answers_here(place, &once).await {
                Answer::Yes => {}
                Answer::No => return Err(down(" on this server")),
                Answer::Nothing => return Err(now()),
            },
            Asks::Public => {}
            Asks::Nobody => {
                return Err(Not::AtAll(format!(
                    "The agent of this server cannot ask the app itself yet, and Sokmo cannot tell that {} leads to \
                     this server.",
                    site.domain
                )));
            }
        }
        if !is_up(remote.health().check(&target.health_url()).await) {
            return Err(down(""));
        }
        let (_, password) = written(&site).ok_or_else(|| not(Stay::OwnAddress.meanwhile()))?;
        let (host, refused) = match self.direction.to() {
            Way::Socket => (
                databases::SOCKET_FOLDERS[0],
                "PostgreSQL does not let this site in without the network.",
            ),
            // Over the socket nobody noticed a password that is wrong.
            Way::Network => (
                "127.0.0.1",
                "PostgreSQL does not take the password of this site over the network.",
            ),
        };
        match databases::ask_sign_in(app, target, host, &password).await {
            Some(LoginLook::Ok) => {}
            Some(_) => return Err(not(refused)),
            None => return Err(now()),
        }
        match Box::pin(self.opens(&site, app, target)).await {
            Answer::Yes => Ok(true),
            Answer::No => Ok(false),
            Answer::Nothing => Err(now()),
        }
    }

    /// `migrate:status` reads the database, which the health page of an app may not do. On a PHP site it takes
    /// the address from the cached configuration, which [`Self::restart`] writes from the `.env` just before.
    async fn opens(&self, site: &Site, app: &Connection, target: &SiteTarget) -> Answer {
        if site.runtime == Runtime::Go {
            return Answer::No;
        }
        let command = site_data::app_command(target, app.agent(), AppCommand::MigrateStatus);
        match commands::capture(&*app.runner, &command).await {
            Ok(out) if out.succeeded => Answer::Yes,
            Ok(out) if !out.disconnected => Answer::No,
            _ => Answer::Nothing,
        }
    }

    async fn try_new(
        &self,
        remote: &dyn Remote,
        options: &DeployOptions,
        held: &Held,
        place: &Place,
        opened: bool,
    ) -> Result<(), Failed> {
        let Place { app, target, .. } = place;
        let back = |reason: &str| Err(Failed::Back(reason.to_owned()));
        // The app key may have come from the server a moment ago.
        let Ok(site) = Site::find_or_fail(held.site.id).await else {
            return back("Sokmo could not read the environment.");
        };
        let Some(environment) = turned(&site, self.direction.to()) else {
            return back(Stay::OwnAddress.meanwhile());
        };
        // From the write on, a site that does not work needs a way back.
        let lines = environments::same_app_key(app, &site, &environment)
            .await
            .map_err(|error| Failed::Before(self.unread(&error)))?;
        let tried = self.with_rows(held, async |_, mut row| {
            update!(row { write_tried: true }).await?;
            Ok(())
        });
        // Another worker puts the address from before back, so nothing may come after it.
        if tried.await.is_err() || !self.is_mine().await {
            return Err(Failed::Lost);
        }
        let known = [environments::contents(&site)];
        if let Err(error) = environments::replace(app, &site, &environment, &known, Some(lines)).await {
            return if error.is::<environments::EnvNotKnown>() || error.is::<NoAppKey>() {
                Err(Failed::Before(self.unread(&error)))
            } else if error.is::<environments::NoAnswer>()
                || error.is::<environments::EnvCutOff>()
                || error.is::<RunnerError>()
            {
                Err(Failed::NoAnswer)
            } else {
                back("Sokmo could not write the environment on the server.")
            };
        }
        if !self.is_mine().await {
            return Err(Failed::Lost);
        }
        match Box::pin(self.restart(&site, app, target)).await {
            Answer::Yes => {}
            Answer::No => return back("The app did not restart."),
            Answer::Nothing => return Err(Failed::NoAnswer),
        }
        let with = self.direction.with();
        match Box::pin(self.answers(remote, options, place)).await {
            Seen::Up => {}
            Seen::Down(here) => {
                return back(&format!("{with}, {} did not answer with 200{here}.", site.health_path));
            }
            Seen::NoAnswer => return Err(Failed::NoAnswer),
            Seen::Unknown => return back("Sokmo could not ask the app itself."),
        }
        if opened {
            match Box::pin(self.opens(&site, app, target)).await {
                Answer::Yes => {}
                Answer::No => return back(&format!("{with}, the app could not open its database.")),
                Answer::Nothing => return Err(Failed::NoAnswer),
            }
        }
        Ok(())
    }

    /// Brings the `.env` that was just written into use.
    async fn restart(&self, site: &Site, app: &Connection, target: &SiteTarget) -> Answer {
        let command = commands::use_environment(target);
        let said = commands::capture(&*app.runner, &command).await;
        let says = |marker: &str| {
            let lines = said.as_ref().map_or(&[][..], |out| &out.lines);
            lines.iter().any(|line| line.trim() == marker)
        };
        let answer = if says(commands::APP_RESTARTED) {
            Answer::Yes
        } else if says(commands::APP_NOT_RESTARTED) {
            Answer::No
        } else {
            Answer::Nothing
        };
        if sites::refresh_units(app, site).await.is_err() {
            tracing::warn!(site_id = site.id, "could not refresh unit states after a tuning");
        }
        answer
    }

    /// Writes what the panel has, however far the change came.
    pub(super) async fn put_back(
        &self,
        remote: &dyn Remote,
        dns: &dyn dns::Resolver,
        options: &DeployOptions,
        held: &Held,
        reason: &str,
    ) -> laravel::Result<After> {
        let Ok(place) = Box::pin(self.reach(remote, dns, &held.site)).await else {
            return self.park(held).await;
        };
        let Place { app, target, .. } = &place;
        let Ok(site) = Site::find_or_fail(held.site.id).await else {
            return self.park(held).await;
        };
        if !self.is_mine().await {
            return Ok(After::Wait(String::new()));
        }
        let old = environments::contents(&site);
        let new = turned(&site, self.direction.to());
        // Nobody knows which of the two is there.
        let known: Vec<&str> = std::iter::once(old).chain(new.as_deref()).collect();
        if let Err(error) = environments::replace(app, &site, old, &known, None).await {
            if error.is::<environments::EnvNotKnown>() {
                let reason =
                    format!("{reason} Somebody changed its .env on the server meanwhile, so Sokmo left it alone.");
                return self.end(held, End::Changed(reason)).await;
            }
            // Waiting for someone to fix the site user or the file could hold up the run forever.
            if let Some(line) = error.downcast_ref::<NoAppKey>()
                && !matches!(line, NoAppKey::Moves)
            {
                return self.end(held, End::Changed(format!("{reason} {line}"))).await;
            }
            return self.park(held).await;
        }
        if !self.is_mine().await {
            return Ok(After::Wait(String::new()));
        }
        let returned = self.direction.returned();
        let (said, alarm, in_use) = match Box::pin(self.restart(&site, app, target)).await {
            // The app can still have the address that did not work.
            Answer::Nothing => {
                self.unanswered(held).await?;
                return self.park(held).await;
            }
            Answer::No if self.can_still_run(held, target).await? => return self.park(held).await,
            Answer::No => (
                "in its settings, but the app did not restart with it. Look at its logs.",
                true,
                false,
            ),
            Answer::Yes => match Box::pin(self.answers(remote, options, &place)).await {
                Seen::Up => ("and the app answers again.", false, true),
                Seen::Down(_) => ("but the app does not answer. Look at its logs.", true, true),
                Seen::NoAnswer => return self.park(held).await,
                Seen::Unknown => ("but Sokmo could not ask the app itself. Look at the site.", true, true),
            },
        };
        let comma = if said.starts_with("in ") { "" } else { "," };
        let reason = format!("{reason} The {returned}{comma} {said}");
        self.end(held, End::Kept { reason, alarm, in_use }).await
    }

    async fn unanswered(&self, held: &Held) -> laravel::Result<()> {
        self.with_rows(held, async |_, mut row| {
            update!(row {
                unanswered_at: laravel::now()
            })
            .await?;
            Ok(())
        })
        .await
    }

    /// Whether a restart that nobody heard of may not be over. The server refuses a second one beside it, so a
    /// "no" says nothing about the app.
    async fn can_still_run(&self, held: &Held, target: &SiteTarget) -> laravel::Result<bool> {
        let row = ServerTuningSite::find_or_fail(held.row_id).await?;
        let longest = i64::try_from(commands::use_environment(target).timeout.as_secs())?;
        let now = laravel::now().timestamp().as_second();
        Ok(row.unanswered_at.is_some_and(|at| now - at.as_second() < longest))
    }

    /// `lost` when the server did not answer.
    async fn turn_back(&self, held: &Held, reason: &str, lost: bool) -> laravel::Result<()> {
        db::transaction(async |_| {
            if mine(self.id, self.claim_id).lock_for_update().first().await?.is_none() {
                return Ok(());
            }
            let mut row = ServerTuningSite::query()
                .lock_for_update()
                .find_or_fail(held.row_id)
                .await?;
            update!(row {
                state: TunedState::Undoing,
                reason: Some(reason),
                unanswered_at: lost.then(|| laravel::now().timestamp()),
            })
            .await?;
            Ok(())
        })
        .await
    }

    /// The server answers, so nothing waits any more.
    async fn goes_on(&self) -> laravel::Result<()> {
        update!(mine(self.id, self.claim_id) {
            error: None::<String>,
            waits_since: None::<Timestamp>,
        })
        .await?;
        Ok(())
    }

    /// Gives a site back that nothing was done to. It has its turn again.
    async fn set_down(&self, held: &Held) -> laravel::Result<()> {
        self.with_rows(held, async |site, mut row| {
            if let Some(mut site) = site {
                hold(&mut site, false).await?;
            }
            update!(row {
                state: TunedState::Waiting,
                holds_site: false,
            })
            .await?;
            Ok(())
        })
        .await
    }

    /// Nobody knows yet that the address from before is in use. The site is free meanwhile, so that it can be
    /// removed when the server never comes back. Only its settings wait, see [`address_waits`].
    async fn park(&self, held: &Held) -> laravel::Result<After> {
        self.with_rows(held, async |site, mut row| {
            if let Some(mut site) = site {
                hold(&mut site, false).await?;
            }
            let untold = row.told_at.is_none();
            update!(row {
                holds_site: false,
                to_tell: untold,
            })
            .await?;
            Ok(())
        })
        .await?;
        Box::pin(tell(held.row_id)).await;
        Ok(After::Wait(format!(
            "Sokmo could not put the address of {} back yet. It tries again by itself.",
            held.site.name
        )))
    }

    /// Ends a site, and with one that did not work the whole run.
    async fn end(&self, held: &Held, end: End) -> laravel::Result<After> {
        let stops = matches!(end, End::Kept { .. } | End::Changed(_));
        self.with_rows(held, async |site, mut row| {
            let to = match self.direction.to() {
                Way::Socket => "socket",
                Way::Network => "network",
            };
            if let Some(mut site) = site {
                if matches!(end, End::Done) {
                    // The site was held, so only its app key can have changed.
                    let environment = turned(&site, self.direction.to()).or_abort(409)?;
                    update!(site {
                        environment: environment.as_str()
                    })
                    .await?;
                }
                hold(&mut site, false).await?;
                let failed = match &end {
                    End::Done => None,
                    End::Left(reason) | End::Kept { reason, .. } | End::Changed(reason) => Some(reason),
                };
                if !matches!(end, End::Left(_)) {
                    create!(AuditLog {
                        team_id: site.team_id,
                        actor_type: ActorType::Sokmo,
                        actor_name: "Sokmo",
                        action: "site.database_way",
                        target: &site.domain,
                        result: if failed.is_some() { "failed" } else { "succeeded" },
                        meta: Some(json!({
                            "to": to,
                            "reason": failed,
                            "back": matches!(end, End::Kept { in_use: true, .. }),
                        })),
                    })
                    .await?;
                }
            }
            let (state, reason, alarm) = match &end {
                End::Done => (TunedState::Done, None, false),
                End::Left(reason) => (TunedState::Left, Some(reason.clone()), false),
                End::Kept { reason, alarm, .. } => (TunedState::Kept, Some(reason.clone()), *alarm),
                End::Changed(reason) => (TunedState::Left, Some(reason.clone()), true),
            };
            update!(row {
                state,
                reason,
                holds_site: false,
                to_tell: alarm,
                finished_at: laravel::now(),
            })
            .await?;
            if stops {
                let error = matches!(end, End::Changed(_)).then(|| {
                    format!(
                        "Somebody changed the .env of {} on the server meanwhile, so Sokmo left it alone. Compare its \
                         DATABASE_URL with the one on the Environment tab.",
                        held.site.name
                    )
                });
                self.finish(TuningState::Stopped, error).await?;
            }
            Ok(())
        })
        .await?;
        Box::pin(tell(held.row_id)).await;
        Ok(if stops { After::Over } else { After::Next })
    }

    /// Runs `write` with the site and its row, if this worker still has the run. The site can be gone.
    async fn with_rows(
        &self,
        held: &Held,
        write: impl AsyncFnOnce(Option<Site>, ServerTuningSite) -> laravel::Result<()>,
    ) -> laravel::Result<()> {
        Box::pin(db::transaction(async |_| {
            let site = Site::query().lock_for_update().find(held.site.id).await?;
            if mine(self.id, self.claim_id).lock_for_update().first().await?.is_none() {
                return Ok(());
            }
            let row = ServerTuningSite::query()
                .lock_for_update()
                .find_or_fail(held.row_id)
                .await?;
            write(site, row).await
        }))
        .await
    }
}

fn is_up(answer: health::Answer) -> bool {
    answer.is_ok_and(|answer| answer.is_up())
}
