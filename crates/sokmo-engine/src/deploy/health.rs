use super::{DeployOptions, DomainProblem};
use crate::diagnosis::HealthTarget;
use crate::health::HealthChecker;
use crate::runner::{OutputStream, RemoteCommand, Runner};
use crate::step::{self, Observer, PlannedStep};
use crate::target::SiteTarget;
use std::time::Duration;
use tokio::time::Instant;

// DNS and the direct HTTPS check may take 5 seconds each, and the panel reads its records in between.
pub(super) const DOMAIN_TIMEOUT: Duration = Duration::from_secs(15);
pub(super) const MIN_POLL: Duration = Duration::from_millis(1);

pub(super) struct HealthReport {
    pub(super) result: Result<(), String>,
    last_status: Option<u16>,
    target: HealthTarget,
    refused: bool,
}

/// What a health check says about the reason.
pub(super) enum Answered<'a> {
    Response(HealthTarget, &'a str, Option<u16>),
    Refused,
    /// The app is fine, and visitors do not reach its server.
    Domain(DomainProblem),
}

impl HealthReport {
    pub(super) async fn answered<'a>(
        &self,
        site: &'a SiteTarget,
        health: &(impl HealthChecker + ?Sized),
    ) -> Option<Answered<'a>> {
        if self.result.is_ok() {
            return None;
        }
        if matches!(self.target, HealthTarget::PublicAfterApp)
            && let Some(problem) = tokio::time::timeout(DOMAIN_TIMEOUT, health.domain_problem())
                .await
                .ok()
                .flatten()
        {
            return Some(Answered::Domain(problem));
        }
        if self.refused {
            return Some(Answered::Refused);
        }
        Some(Answered::Response(self.target, &site.health_path, self.last_status))
    }
}

/// Checks the site after a switch. When the agent can, the app itself has to answer on its own server
/// first: the domain can still lead to another server, which answers `200` for a site that is broken here.
pub(super) async fn health_check<R, H, O>(
    site: &SiteTarget,
    options: &DeployOptions,
    runner: &R,
    health: &H,
    observer: &mut O,
    planned: &PlannedStep,
) -> HealthReport
where
    R: Runner + ?Sized,
    H: HealthChecker + ?Sized,
    O: Observer + ?Sized,
{
    if !options.ask_app {
        let public = Asked::<R, H>::Public(health, site.health_url());
        return poll(&public, options.health_passes, options, observer, planned).await;
    }
    let app = match crate::agent::site_answer(site.id, &site.health_path) {
        Ok(command) => Asked::<R, H>::App(runner, command, &site.health_path),
        Err(error) => {
            return HealthReport {
                result: Err(error.to_string()),
                last_status: None,
                target: HealthTarget::App,
                refused: false,
            };
        }
    };
    let report = poll(&app, options.health_passes, options, observer, planned).await;
    if report.result.is_err() {
        return report;
    }
    step::say(observer, planned, "The app answers on this server.".into());
    if options.domain_elsewhere {
        let domain = &site.domain;
        let line = format!("{domain} leads to another address than this server, so another server can answer there.");
        step::say(observer, planned, line);
    }
    // The app has shown that it stays up.
    let mut report = poll(
        &Asked::<R, H>::Public(health, site.health_url()),
        1,
        options,
        observer,
        planned,
    )
    .await;
    match &mut report.result {
        Ok(()) => step::say(observer, planned, "The public address answers.".into()),
        Err(reason) => reason.insert_str(0, "The app itself answered on its server, but "),
    }
    report
}

/// Who a health check asks.
enum Asked<'a, R: ?Sized, H: ?Sized> {
    /// The app on its own server, through the agent, for this path.
    App(&'a R, RemoteCommand, &'a str),
    /// The public address.
    Public(&'a H, String),
}

impl<R: Runner + ?Sized, H: HealthChecker + ?Sized> Asked<'_, R, H> {
    /// The status, and for the public address how long it took. `Err` without an answer.
    async fn ask(&self) -> Result<(u16, Option<Duration>), String> {
        let (runner, command) = match self {
            Self::App(runner, command, _) => (runner, command),
            Self::Public(health, url) => {
                let response = health.check(url).await.map_err(|error| error.to_string())?;
                return Ok((response.status, Some(response.elapsed)));
            }
        };
        let mut running = runner.run(command).await.map_err(|error| error.to_string())?;
        let (mut status, mut last) = (None, String::new());
        while let Some(line) = running.next_line().await {
            if line.stream == OutputStream::Stdout {
                status = line.text.trim().parse().ok();
            }
            last = line.text;
        }
        let exit = running.wait().await.map_err(|error| error.to_string())?;
        match status {
            Some(0) if exit.success() => Err("gave no answer".into()),
            Some(status) if exit.success() => Ok((status, None)),
            _ => Err(format!("could not be asked: {last}")),
        }
    }

    /// The request, as the log shows it.
    fn request(&self) -> String {
        match self {
            Self::App(_, _, path) => format!("GET {path} on this server"),
            Self::Public(_, url) => format!("GET {url}"),
        }
    }

    fn name(&self) -> &str {
        match self {
            Self::App(..) => "The app itself",
            Self::Public(_, url) => url,
        }
    }
}

/// Asks until the answer was `200` for `needed` times in a row or the time runs out.
async fn poll<R, H, O>(
    asked: &Asked<'_, R, H>,
    needed: u32,
    options: &DeployOptions,
    observer: &mut O,
    planned: &PlannedStep,
) -> HealthReport
where
    R: Runner + ?Sized,
    H: HealthChecker + ?Sized,
    O: Observer + ?Sized,
{
    let (request, name) = (asked.request(), asked.name());
    let mut last_status = None;
    let mut refused = false;
    let deadline = Instant::now() + options.health_timeout;
    let needed = needed.max(1);
    let mut attempt = 0u32;
    let mut in_a_row = 0u32;
    let mut ever_up = false;
    let result = loop {
        attempt += 1;
        let remaining = deadline.saturating_duration_since(Instant::now());
        let last = match tokio::time::timeout(remaining.max(MIN_POLL), asked.ask()).await {
            Ok(Ok((200, elapsed))) => {
                last_status = Some(200);
                in_a_row += 1;
                ever_up = true;
                let took = elapsed.map_or(String::new(), |elapsed| format!(" in {} ms", elapsed.as_millis()));
                step::say(
                    observer,
                    planned,
                    format!("Attempt {attempt}: {request} answered 200{took} ({in_a_row} of {needed} in a row)"),
                );
                if in_a_row >= needed {
                    break Ok(());
                }
                "answered 200".to_owned()
            }
            other => {
                in_a_row = 0;
                let last = match other {
                    Ok(Ok((status, _))) => {
                        last_status = Some(status);
                        format!("answered {status}")
                    }
                    Ok(Err(error)) => error,
                    Err(_) => "did not answer in time".to_owned(),
                };
                step::say(observer, planned, format!("Attempt {attempt}: {request} {last}"));
                last
            }
        };
        if Instant::now() + options.health_interval >= deadline {
            refused = matches!(asked, Asked::Public(..)) && crate::health::refused(&last);
            let seconds = options.health_timeout.as_secs();
            break Err(if ever_up {
                format!(
                    "{name} answered 200 but did not stay up: it must answer 200 {needed} times in a row within \
                     {seconds} seconds (last: {last})"
                )
            } else {
                format!("{name} did not answer 200 within {seconds} seconds (last: {last})")
            });
        }
        tokio::time::sleep(options.health_interval).await;
    };
    HealthReport {
        result,
        last_status,
        refused,
        target: match asked {
            Asked::App(..) => HealthTarget::App,
            Asked::Public(..) if options.ask_app => HealthTarget::PublicAfterApp,
            Asked::Public(..) => HealthTarget::PublicOnly,
        },
    }
}
