use std::net::IpAddr;

use laravel::config::Section;
use laravel::container::Inject;
use laravel::model::{create, update};
use laravel::queue::{Queueable, job};
use serde_json::json;
use sokmo_engine::{ProvisionOutcome, ProvisionPlan, ProvisionScripts, ServerTarget, run_provision};

use crate::actions::local_server::{self, STEPS};
use crate::actions::{found_programs, own_pairs, server_agents, server_pairs, server_visitors};
use crate::config::sokmo::Sokmo;
use crate::jobs::CollectServerMetrics;
use crate::models::{ActorType, AuditLog, ProvisionStep, Server, ServerStatus, StepStatus, WebServer};

use crate::notifications;
use crate::services::local_server::{Found, LocalServer};
use crate::services::remote::{Remote, private_key};
use crate::services::ssh_keys;
use crate::services::step_log::{self, StepSink};
use crate::support::writes::once;

/// Uses the local service on this machine and the provisioning scripts on other servers.
///
/// A remote run skips the steps an earlier run finished (`servers.provision_step`), so retrying a failed
/// provision continues at the step that failed. Each step's status, output and duration go to
/// `provision_steps` while it runs.
#[derive(Queueable)]
pub struct ProvisionServer {
    pub server: Server,
    #[serde(default)]
    pub maintenance_id: Option<laravel::str::Uuid>,
}

impl ProvisionServer {
    pub fn new(server: Server) -> Self {
        Self {
            maintenance_id: server.maintenance_id,
            server,
        }
    }
}

#[job(name = "servers.provision", queue = "maintenance", tries = 1, timeout = 3.hours())]
impl ProvisionServer {
    async fn handle(self, remote: Inject<dyn Remote>, config: Section<Sokmo>) -> laravel::Result<()> {
        let Some(server) = laravel::db::transaction(async |_| {
            let mut server = Server::query().lock_for_update().find_or_fail(self.server.id).await?;
            if server.known_status() != ServerStatus::Provisioning
                || !server.knows_agent_phase()
                || server.maintenance_claimed
                || server.maintenance_id != self.maintenance_id
            {
                return Ok(None);
            }
            update!(server {
                maintenance_claimed: true,
                provision_started_at: laravel::now(),
                provision_error: None::<String>,
            })
            .await?;
            Ok(Some(server))
        })
        .await?
        else {
            return Ok(());
        };

        let mut sink = ProvisionSteps::prepare(&server).await?;
        let outcome = if server.runs_panel {
            Box::pin(install_local(&server, &mut sink)).await?
        } else {
            Box::pin(scripts(&server, &*remote, &config, &mut sink)).await?
        };
        let mut server = Server::find_or_fail(server.id).await?;
        if !server.known() || !server.knows_agent_phase() {
            return Ok(());
        }
        let outcome = if outcome == ProvisionOutcome::Succeeded {
            Box::pin(sign_in(&mut server, &*remote, &mut sink)).await?
        } else {
            outcome
        };
        let (result, meta) = match &outcome {
            ProvisionOutcome::Succeeded => ("succeeded", json!({ "server_id": server.id })),
            ProvisionOutcome::Failed { position, step, reason } => {
                sink.fail_unstarted(i16::from(*position), reason).await?;
                laravel::db::transaction(async |_| {
                    if !server.runs_panel {
                        found_programs::note(&mut server, reason).await?;
                    }
                    server.setup_stopped(reason).await
                })
                .await?;
                (
                    "failed",
                    json!({ "server_id": server.id, "step": step, "reason": reason }),
                )
            }
        };

        once(create!(AuditLog {
            team_id: server.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: "server.provision",
            target: &server.name,
            result,
            meta,
        }))
        .await?;

        // A question on its page is not a failure to tell the team about.
        if server.known_status() != ServerStatus::Waiting {
            notifications::provision_finished(&server, &outcome).await;
        }
        if outcome == ProvisionOutcome::Succeeded {
            server_pairs::server_ready(server.id).await;
        }

        Ok(())
    }
}

async fn scripts(
    server: &Server,
    remote: &dyn Remote,
    config: &Sokmo,
    sink: &mut ProvisionSteps,
) -> laravel::Result<ProvisionOutcome> {
    let role = server.role.provisioning()?;
    let completed = role.progress(server.provision_step.clamp(0, 7) as u8);
    let steps = role.steps(server.web_server.engine()?);
    let failed = |reason: String| ProvisionOutcome::Failed {
        position: completed + 1,
        step: steps[usize::from(completed)].0,
        reason,
    };
    let kept_open = own_pairs::kept_open(server).await?;
    let outcome = if completed == 7 || server.ssh_user == sokmo_engine::agent::USER {
        ProvisionOutcome::Succeeded
    } else {
        match remote.connect(server).await {
            Err(error) => failed(error.to_string()),
            Ok(connection) => match plan(server, &connection.target, config, &kept_open) {
                Err(reason) => failed(reason),
                Ok(mut plan) => {
                    if !server.console_access && completed < 4 {
                        let panel = server
                            .ssh_public_key
                            .as_deref()
                            .and_then(crate::services::ssh_keys::fingerprint);
                        let keys = crate::actions::connect::owner_keys(server).await?;
                        plan = plan.require_owner_key(keys, panel.as_deref());
                        if !crate::actions::connect::made_here(server).await? {
                            plan = plan.require_sign_in();
                        }
                    }
                    plan = plan.with_restart_wait(remote.restart_wait());
                    if sink.step(2).is_some_and(|step| step.restarts) {
                        plan = plan.after_restart();
                    }
                    let (observer, events) = step_log::channel();
                    let engine = async {
                        let mut observer = observer;
                        run_provision(&plan, &*connection.runner, &mut observer, completed).await
                    };
                    let (outcome, stored) = tokio::join!(engine, step_log::record(events, sink));
                    stored?;
                    outcome
                }
            },
        }
    };
    Ok(outcome)
}

async fn install_local(server: &Server, sink: &mut ProvisionSteps) -> laravel::Result<ProvisionOutcome> {
    let local = laravel::resolve::<LocalServer>().await?;
    sink.started(1, STEPS[0].1, "").await?;
    let start = std::time::Instant::now();
    let report = local.report().await;
    let key = local_server::check(&local, &report)
        .map_err(laravel::Error::msg)
        .and_then(|()| private_key(server))
        .and_then(|key| {
            ssh_keys::public_key(key).map_err(|_| {
                laravel::Error::msg("Sokmo cannot read its agent key. Restore a panel copy with the original key.")
            })
        });
    let public = match key {
        Ok(public) => public,
        Err(error) => return sink.local_failure(1, error.to_string(), start).await,
    };
    sink.finished(1, StepStatus::Ok, "", start.elapsed().as_millis() as i32)
        .await?;
    sink.started(2, STEPS[1].1, "").await?;
    let start = std::time::Instant::now();
    let Found { address, port, host } = match local.install(&public).await {
        Ok(found) => found,
        Err(reason) => return sink.local_failure(2, reason, start).await,
    };
    update!(Server::query().filter(Server::id.eq(server.id)) {
        ip_address: address.unwrap_or(server.ip_address),
        ssh_port: i32::from(port),
        host_key: Some(host.as_str()),
        host_key_fingerprint: ssh_keys::fingerprint(&host),
        host_key_trusted_at: laravel::now(),
    })
    .await?;
    sink.finished(2, StepStatus::Ok, "", start.elapsed().as_millis() as i32)
        .await?;
    Ok(ProvisionOutcome::Succeeded)
}

async fn sign_in(
    server: &mut Server,
    remote: &dyn Remote,
    sink: &mut ProvisionSteps,
) -> laravel::Result<ProvisionOutcome> {
    let (position, step) = if server.runs_panel {
        sink.started(3, STEPS[2].1, "").await?;
        (3, STEPS[2].0)
    } else {
        let label = server.role.provisioning()?.steps(server.web_server.engine()?)[7].1;
        sink.started(8, label, "bash ops/provision/08-agent.sh").await?;
        sink.output(8, "Installing the Sokmo agent, then signing in with its own key.\n")
            .await?;
        (8, "agent")
    };
    let start = std::time::Instant::now();
    let result = Box::pin(server_agents::enroll(remote, server)).await;
    let elapsed = start.elapsed().as_millis() as i32;
    if let Err(error) = result {
        let reason = error.to_string();
        sink.finished(position, StepStatus::Failed, &reason, elapsed).await?;
        return Ok(ProvisionOutcome::Failed {
            position: position as u8,
            step,
            reason,
        });
    }
    laravel::db::transaction(async |_| {
        sink.finished(position, StepStatus::Ok, "Agent verified.", elapsed)
            .await?;
        update!(server {
            status: ServerStatus::Ready,
            provision_step: position,
        })
        .await?;
        server_visitors::start(server).await?;
        server_agents::finish(server).await
    })
    .await?;
    // Setup is committed. If the queue is down, the check stays due for the schedule.
    let check = CollectServerMetrics { server: server.clone() };
    if let Err(error) = check.dispatch().await {
        tracing::warn!(server_id = server.id, %error, "could not queue the first server check");
    }
    Ok(ProvisionOutcome::Succeeded)
}

fn plan(server: &Server, target: &ServerTarget, config: &Sokmo, kept_open: &[String]) -> Result<ProvisionPlan, String> {
    let scripts = ProvisionScripts::from_dir(
        &laravel::config().app.base_path.join("ops/provision"),
        target.web_server,
    )
    .map_err(|error| format!("Sokmo could not read its provision scripts: {error}"))?;
    let mut env = vec![("SOKMO_POSTGRES_VERSION".to_owned(), server.postgres_version.to_string())];
    if server.role == crate::models::ServerRole::Database
        && let Some(IpAddr::V4(ip)) = server.private_ip_address
        && ip.is_private()
    {
        env.push(("SOKMO_PRIVATE_IPV4".to_owned(), ip.to_string()));
    }
    if !kept_open.is_empty() {
        env.push(("SOKMO_KEEP_OPEN".to_owned(), kept_open.join(" ")));
    }
    let agreed = server.agreed_programs();
    if !agreed.is_empty() {
        env.push(("SOKMO_AGREED_PROGRAMS".to_owned(), agreed.join(" ")));
    }
    // Its own key is there when a setup begins again.
    let own = server.agent_key();
    let keys: Vec<_> = server.agreed_key().into_iter().chain(own.as_deref()).collect();
    if !keys.is_empty() {
        env.push(("SOKMO_AGREED_KEYS".to_owned(), keys.join(" ")));
    }
    if server.found.is_none() {
        // Nothing ran here before. The server itself still checks that it is new.
        env.push(("SOKMO_RESTART_NEW_SERVER".to_owned(), "1".to_owned()));
    }
    if let Some(email) = &config.acme_email {
        if server.web_server == WebServer::Nginx && email.contains(['=', '#']) {
            return Err(format!(
                "With Nginx, SOKMO_ACME_EMAIL cannot have = or # in it: {email}"
            ));
        }
        env.push(("SOKMO_ACME_EMAIL".to_owned(), email.clone()));
    }
    if let Some(panel_ip) = config.panel_ip() {
        if !is_address_list(panel_ip) {
            return Err(format!(
                "SOKMO_PANEL_IP must be IP addresses or networks, such as 198.51.100.7 or 2001:db8::/64, got: {panel_ip}"
            ));
        }
        env.push(("SOKMO_PANEL_IP".to_owned(), panel_ip.to_owned()));
    }

    ProvisionPlan::for_role(
        target,
        scripts,
        &env,
        server.role.provisioning().map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())
}

/// Whether `list` is IPv4 or IPv6 addresses or networks, separated by commas or spaces: what step
/// 6 accepts for `SOKMO_PANEL_IP`.
fn is_address_list(list: &str) -> bool {
    let mut items = list.split([',', ' ', '\t']).filter(|item| !item.is_empty()).peekable();
    items.peek().is_some()
        && items.all(|item| {
            let (address, prefix) = item.split_once('/').unwrap_or((item, ""));
            let Ok(address) = address.parse::<IpAddr>() else {
                return false;
            };
            let max = if address.is_ipv4() { 32 } else { 128 };
            prefix.is_empty()
                || (prefix.bytes().all(|b| b.is_ascii_digit()) && prefix.parse::<u8>().is_ok_and(|bits| bits <= max))
        })
}

/// The server's step rows, kept up to date while provisioning runs.
pub struct ProvisionSteps {
    server_id: u64,
    role: sokmo_engine::provision::ProvisionRole,
    steps: Vec<ProvisionStep>,
    completed: i16,
}

impl ProvisionSteps {
    async fn local_failure(
        &mut self,
        position: i16,
        reason: String,
        start: std::time::Instant,
    ) -> laravel::Result<ProvisionOutcome> {
        self.finished(
            position,
            StepStatus::Failed,
            &reason,
            start.elapsed().as_millis() as i32,
        )
        .await?;
        Ok(ProvisionOutcome::Failed {
            position: position as u8,
            step: STEPS[position as usize - 1].0,
            reason,
        })
    }

    /// Makes sure the rows exist, and resets the steps that have not finished yet.
    async fn prepare(server: &Server) -> laravel::Result<Self> {
        let role = server.role.provisioning()?;
        let ordinary = role.steps(server.web_server.engine()?);
        let steps = if server.runs_panel { &STEPS[..] } else { &ordinary[..] };
        for (position, &(key, label)) in (1i16..).zip(steps) {
            let status = if !role.needs(key) {
                StepStatus::Skipped
            } else if position <= server.provision_step {
                StepStatus::Ok
            } else {
                StepStatus::Pending
            };
            let existing = ProvisionStep::query()
                .filter(ProvisionStep::server_id.eq(server.id) & ProvisionStep::position.eq(position))
                .first()
                .await?;

            match existing {
                Some(mut step) if position > server.provision_step => {
                    update!(step {
                        status,
                        output: "",
                        started_at: None::<laravel::time::Timestamp>,
                        duration_ms: None::<i32>,
                    })
                    .await?;
                }
                Some(mut step) if position == 1 && server.console_access && step.status == StepStatus::Failed => {
                    // A resumed run can fail the access check even after step 1 originally passed.
                    update!(step {
                        status: StepStatus::Ok,
                        output: "Provider console access confirmed.",
                    })
                    .await?;
                }
                Some(_) => {}
                None => {
                    once(create!(ProvisionStep {
                        server_id: server.id,
                        position,
                        key,
                        label,
                        command: if server.runs_panel {
                            String::new()
                        } else {
                            format!("bash ops/provision/{position:02}-…")
                        },
                        status,
                    }))
                    .await?;
                }
            }
        }

        let steps = ProvisionStep::query()
            .filter(ProvisionStep::server_id.eq(server.id))
            .order_by(ProvisionStep::position)
            .get()
            .await?;

        Ok(Self {
            server_id: server.id,
            role,
            steps,
            completed: server.provision_step,
        })
    }

    fn step(&mut self, position: i16) -> Option<&mut ProvisionStep> {
        self.steps.iter_mut().find(|step| step.position == position)
    }

    /// Marks the step that could not start as failed, for failures before the engine ran it.
    async fn fail_unstarted(&mut self, position: i16, reason: &str) -> laravel::Result<()> {
        if let Some(step) = self.step(position)
            && step.status == StepStatus::Pending
        {
            update!(step {
                status: StepStatus::Failed,
                output: format!("{reason}\n"),
                duration_ms: 0,
            })
            .await?;
        }

        Ok(())
    }
}

impl StepSink for ProvisionSteps {
    async fn started(&mut self, position: i16, label: &str, command: &str) -> laravel::Result<()> {
        if let Some(step) = self.step(position) {
            update!(step {
                status: StepStatus::Running,
                label,
                command,
                output: "",
                started_at: laravel::now(),
            })
            .await?;
        }

        Ok(())
    }

    async fn output(&mut self, position: i16, output: &str) -> laravel::Result<()> {
        if let Some(step) = self.step(position) {
            update!(step { output }).await?;
        }

        Ok(())
    }

    async fn restarting(&mut self, position: i16) -> laravel::Result<()> {
        if let Some(step) = self.step(position) {
            update!(step { restarts: true }).await?;
        }

        Ok(())
    }

    async fn finished(
        &mut self,
        position: i16,
        status: StepStatus,
        output: &str,
        duration_ms: i32,
    ) -> laravel::Result<()> {
        // Preserve both completed runs and the role skips recorded in prepare.
        if status == StepStatus::Skipped {
            // Step 2 shows the wait for a restart. Its work is still to come when the next check fails after that.
            if let Some(step) = self.step(position)
                && step.status == StepStatus::Running
            {
                update!(step {
                    status: StepStatus::Pending
                })
                .await?;
            }
            return Ok(());
        }

        if let Some(step) = self.step(position) {
            update!(step {
                status,
                output,
                duration_ms,
            })
            .await?;
        }

        if status == StepStatus::Ok && position > self.completed {
            // Each finished step counts at once, so a crash later resumes after it.
            update!(Server::query().filter(Server::id.eq(self.server_id)) {
                provision_step: i16::from(self.role.progress(position as u8)),
            })
            .await?;
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::is_address_list;

    #[test]
    fn panel_addresses_match_what_step_six_accepts() {
        assert!(is_address_list("198.51.100.7"));
        assert!(is_address_list("198.51.100.7, 2001:db8::/64"));
        assert!(is_address_list("10.0.0.0/8 192.0.2.1"));
        assert!(!is_address_list(""));
        assert!(!is_address_list("panel.example.com"));
        assert!(!is_address_list("198.51.100.7/33"));
        assert!(!is_address_list("198.51.100.7; reboot"));
    }
}
