use laravel::container::Inject;
use laravel::model::{create, update};
use laravel::queue::{Queueable, job};
use laravel::{cache, db, prelude::*};
use serde_json::json;
use sokmo_engine::{SitePlan, SiteSetupOutcome, SiteTemplates, StepEvent, run_site_setup};

use crate::actions::environments::{self, baseline, with_key, with_missing};
use crate::models::{
    ActorType, AuditLog, Deployment, DeploymentStatus, Server, ServerStatus, SetupStatus, Site, SiteDatabase,
};
use crate::services::commands;
use crate::services::remote::{Connection, Remote};
use crate::support::redact::Redactor;

/// Puts a new site on its server: a PostgreSQL role and database, the systemd units, the Caddy
/// site block, the scheduler's timer, and the first `shared/.env`.
///
/// It shares the site's lock with deploys: it does not start while a deploy is queued or running,
/// and no deploy starts while it runs.
#[derive(Queueable)]
pub struct SetUpSite {
    pub site: Site,
}

#[job(name = "sites.set_up", tries = 1, timeout = 20.minutes(), unique_for = 30.minutes())]
impl SetUpSite {
    fn unique_id(&self) -> u64 {
        self.site.id
    }

    async fn handle(self, remote: Inject<dyn Remote>) -> laravel::Result<()> {
        // A site on a server that is still provisioning waits: provisioning sets it up when it ends.
        let server = Server::find_or_fail(self.site.server_id).await?;
        if server.status != ServerStatus::Ready {
            return Ok(());
        }

        let Some(mut site) = claim(self.site.server_id, self.site.id).await? else {
            return Ok(());
        };

        let result = set_up(&*remote, &mut site).await;
        let mut site = Site::find_or_fail(site.id).await?;

        let (result, meta) = match result {
            Ok(()) => {
                update!(site {
                    setup_status: SetupStatus::Ok,
                    setup_error: None::<String>,
                })
                .await?;
                ("succeeded", json!({}))
            }
            Err(error) => {
                let reason = Redactor::for_site(&site).redact(&error.to_string());
                update!(site {
                    setup_status: SetupStatus::Failed,
                    setup_error: Some(reason.as_str()),
                })
                .await?;
                ("failed", json!({ "reason": reason }))
            }
        };

        create!(AuditLog {
            team_id: site.team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: "site.setup",
            target: &site.domain,
            result,
            meta,
        })
        .await?;

        Ok(())
    }
}

/// Marks the setup as running, unless a deploy of the site is queued or running.
async fn claim(server_id: u64, site_id: u64) -> laravel::Result<Option<Site>> {
    db::transaction(async |_| {
        let server = Server::query()
            .filter(Server::id.eq(server_id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        if server.switching_agent {
            return Ok(None);
        }
        let mut site = Site::query()
            .filter(Site::id.eq(site_id))
            .lock_for_update()
            .first_or_fail()
            .await?;

        let deploying = Deployment::query()
            .filter(Deployment::site_id.eq(site_id))
            .filter(Deployment::status.is_in([DeploymentStatus::Queued, DeploymentStatus::Running]))
            .exists()
            .await?;
        if deploying || site.setup_status == SetupStatus::Running {
            return Ok(None);
        }

        update!(site {
            setup_status: SetupStatus::Running,
            setup_error: None::<String>,
        })
        .await?;

        Ok(Some(site))
    })
    .await
}

impl SetUpSite {
    pub(crate) async fn stage(site: &Site) -> Option<String> {
        if matches!(site.setup_status, SetupStatus::Running | SetupStatus::Failed) {
            cache::get(&format!("site-setup:{}", site.public_id))
                .await
                .ok()
                .flatten()
        } else {
            None
        }
    }
}

// Progress is best effort. A cache outage must never stop the setup.
async fn progress(site: &Site, stage: &str) {
    let _ = cache::put(&format!("site-setup:{}", site.public_id), stage, 30.minutes()).await;
}

async fn set_up(remote: &dyn Remote, site: &mut Site) -> laravel::Result<()> {
    progress(site, "connect").await;
    let server = Server::find_or_fail(site.server_id).await?;
    if server.status != ServerStatus::Ready {
        return Err(laravel::Error::msg(format!(
            "{} is not provisioned yet. Sokmo sets the site up once it is.",
            server.name
        )));
    }

    let target = site.target()?;
    let connection = remote.connect(&server).await?;
    progress(site, "account").await;

    if connection.agent() {
        let apply = sokmo_engine::agent::apply(
            site.shared_with.map(|id| id.to_string()),
            site.public_id.to_string(),
            &target,
        )?;
        commands::require(&connection, &apply).await?;
    } else {
        let account = sokmo_engine::site::root_account(&target, &site.public_id.to_string())?;
        commands::require(&connection, &account).await?;
    }
    progress(site, "database").await;
    create_database(&connection, site).await?;
    progress(site, "files").await;

    let environment = with_missing(
        site.environment.as_deref().map(String::as_str).unwrap_or_default(),
        &baseline(site, None),
    );
    update!(site {
        environment: environment.as_str()
    })
    .await?;

    if connection.agent() {
        let directories = sokmo_engine::site::agent_directories(&target, environment)?;
        commands::require(&connection, &directories).await?;
        progress(site, "environment").await;
        return environments::push(&connection, site).await;
    }
    let templates = SiteTemplates::from_dir(&laravel::config().app.base_path.join("ops/templates"))
        .map_err(|error| laravel::Error::msg(format!("Sokmo could not read its site templates: {error}")))?;
    let files = templates.render(&target, sokmo_engine::WORKER_STOP_SECS)?;
    let plan = SitePlan::new(&connection.target, &target, &files, Some(environment))?;

    let mut output = Vec::new();
    let outcome = run_site_setup(&plan, &*connection.runner, &mut |event: StepEvent| {
        if let StepEvent::Output { line, .. } = event {
            output.push(line.text);
        }
    })
    .await;
    if let SiteSetupOutcome::Failed { reason, .. } = outcome {
        return Err(laravel::Error::msg(reason));
    }

    progress(site, "environment").await;
    // The plan writes `.env` only when the server has none; writing it again keeps the server in
    // step with the panel when the setup runs a second time.
    environments::push(&connection, site).await
}

/// The site's role and database, once. The password goes into `DATABASE_URL` and nowhere else.
async fn create_database(connection: &Connection, site: &mut Site) -> laravel::Result<()> {
    if site.databases().exists().await? {
        return Ok(());
    }

    let name = site.database_name();
    let password = laravel::str::random(32);
    let owner = site.public_id.to_string();
    let command = if connection.agent() {
        commands::agent_database(site.id, &password)?
    } else {
        commands::create_database(&name, &password, &owner)?
    };
    let created = commands::capture(&*connection.runner, &command).await?;
    if !created.succeeded {
        let reason = created.last_line().replace(&password, "[redacted]");
        return Err(laravel::Error::msg(format!(
            "Creating the database {name} failed with {}: {reason}",
            created.exit
        )));
    }

    create!(SiteDatabase {
        site: &*site,
        name: &name,
        username: &name,
    })
    .await?;

    let url = format!("postgres://{name}:{password}@127.0.0.1:5432/{name}");
    let environment = with_key(
        site.environment.as_deref().map(String::as_str).unwrap_or_default(),
        "DATABASE_URL",
        &url,
    );
    update!(site {
        environment: environment.as_str()
    })
    .await?;

    Ok(())
}
