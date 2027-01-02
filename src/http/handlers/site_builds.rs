//! Where a site is built and how, on the Build page of its settings.

use laravel::db;
use laravel::inertia;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::{Sometimes, invalid};
use serde::Serialize;
use serde_json::{Map, Value, json};
use sokmo_engine::build::INSTALL;

use crate::actions::build_frontends::{FRONTEND_STEPS, MANAGERS};
use crate::actions::build_memory::{self, Memory};
use crate::actions::build_settings::{self, Changes};
use crate::actions::frontend_choice::FrontendChanges;
use crate::actions::kept_packages::{self, PackagesUsed};
use crate::actions::server_builds;
use crate::actions::{build_frontends, deployments, server_composers};
use crate::http::resources::SiteFrontend;
use crate::models::{
    BuildPackages, BuildState, BuildsOn, NextPush, Runtime, Server, ServerComposer, Site, SitePolicy, User, short_sha,
};

#[laravel::input]
#[validate(authorize(SitePolicy::update, route))]
pub struct NewBuildSettings {
    #[validate(one_of([BuildsOn::Github, BuildsOn::Server]))]
    pub builds_on: Option<BuildsOn>,
    #[validate(between(400, 4096))]
    pub memory_mib: Sometimes<Option<u32>>,
    #[validate(max_length(8192))]
    pub install: Sometimes<Option<String>>,
    #[validate(max_length(8192))]
    pub before_live: Sometimes<Option<String>>,
    #[validate(max_length(8192))]
    pub after_live: Sometimes<Option<String>>,
    #[validate(max_length(32768))]
    pub composer_auth: Sometimes<Option<String>>,
    #[validate(max_length(8))]
    pub node: Sometimes<Option<String>>,
    #[validate(max_length(8))]
    pub package_manager: Sometimes<Option<String>>,
    #[validate(max_length(8192))]
    pub frontend_install: Sometimes<Option<String>>,
    #[validate(max_length(8192))]
    pub frontend_build: Sometimes<Option<String>>,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    site: Site,
    Valid(input): Valid<NewBuildSettings>,
) -> laravel::Result<Redirect> {
    let before = site.builds_on;
    let waited = site.next_push.is_some();
    let manager = match input.package_manager.present() {
        None => Sometimes::Missing,
        Some(None) => Sometimes::Present(None),
        Some(Some(name)) => match MANAGERS.into_iter().find(|manager| manager.name() == name) {
            Some(manager) => Sometimes::Present(Some(manager)),
            None => invalid!(package_manager => "Choose npm, pnpm, Yarn or Bun."),
        },
    };
    let changes = Changes {
        builds_on: input.builds_on,
        memory_mib: input.memory_mib,
        install: input.install,
        before_live: input.before_live,
        after_live: input.after_live,
        composer_auth: input.composer_auth,
        frontend: FrontendChanges {
            node: input.node,
            manager,
            install: input.frontend_install,
            build: input.frontend_build,
        },
    };
    let site = Box::pin(build_settings::save(&user, &site, changes)).await?;
    let message = match site.builds_on {
        BuildsOn::Unknown => invalid!(build => BuildsOn::UNKNOWN),
        now if now == before => "Saved. The next build uses it.",
        BuildsOn::Server if waited => "The server builds the waiting push now.",
        BuildsOn::Server => "The next push builds on the server of this site.",
        BuildsOn::Github if waited && before == BuildsOn::Unknown => {
            "GitHub Actions builds the waiting push now. If it does not go live, press Deploy now."
        }
        // GitHub's message about it can have come already, and was left out.
        BuildsOn::Github if waited => {
            "GitHub Actions builds this site now. If the push that waited for the server does not go live, press \
             Deploy now."
        }
        BuildsOn::Github => "The next push builds with GitHub Actions.",
    };
    inertia::flash("success", message)?;
    Ok(redirect!(super::sites::show, &site, "build"))
}

/// The Composer that a build on a server uses.
#[derive(Clone, Serialize)]
pub struct BuildComposer {
    version: Option<String>,
    /// The first build brings it.
    installs_first: bool,
}

impl BuildComposer {
    /// `newest` is the version that a server without one gets.
    pub fn of(here: Option<&ServerComposer>, newest: Option<&str>) -> Self {
        Self {
            version: here.map_or(newest.map(str::to_owned), |here| Some(here.version.clone())),
            installs_first: here.is_none(),
        }
    }
}

#[derive(Serialize)]
pub struct SiteBuildSettings {
    builds_on: BuildsOn,
    refusal: Option<String>,
    commands: Commands,
    /// `None` for an app without one, and while GitHub Actions builds it.
    frontend: Option<SiteFrontend>,
    /// Why this server cannot build an app with a frontend, for a site whose app nobody read yet.
    frontend_refusal: Option<String>,
    /// It can, and has too little memory for it.
    too_small: Option<String>,
    /// The same for Vue and Svelte. The branch can say which library it is before any build has read the code.
    too_small_for_heavy: Option<String>,
    /// The sign-in itself never leaves the panel.
    has_composer_auth: bool,
    memory: BuildMemory,
    waiting_push: Option<NextPush>,
    tries_first: bool,
    composer: Option<BuildComposer>,
    last: Vec<LastBuild>,
}

#[derive(Serialize)]
struct Commands {
    install: Command,
    before_live: Command,
    after_live: Command,
}

#[derive(Serialize)]
struct Command {
    value: Option<String>,
    suggestion: Option<&'static str>,
    custom: bool,
}

impl Command {
    fn of(own: Option<String>, suggestion: Option<&'static str>, shown: bool) -> Self {
        Self {
            custom: own.is_some(),
            value: match own {
                Some(own) => shown.then_some(own),
                None => suggestion.map(str::to_owned),
            },
            suggestion,
        }
    }
}

#[derive(Serialize)]
struct BuildMemory {
    limit_mib: u32,
    suggested_mib: u32,
    custom: bool,
    /// The most of the last few good builds. One with kept packages can need less than the next one without.
    peak_mib: Option<i32>,
    free_mib: Option<u32>,
}

#[derive(Serialize)]
struct LastBuild {
    deployment_id: Uuid,
    sha: String,
    state: BuildState,
    at: Timestamp,
    total_ms: Option<i64>,
    peak_mib: Option<i32>,
    steps: Map<String, Value>,
    packages: Vec<PackagesUsed>,
    /// On the server that the site has now.
    #[serde(skip)]
    here: bool,
}

impl LastBuild {
    fn made_a_frontend_here(&self) -> bool {
        self.here && self.steps.contains_key(FRONTEND_STEPS[1].0)
    }
}

#[derive(db::FromRow)]
struct LastRow {
    deployment_id: Uuid,
    sha: String,
    state: BuildState,
    at: Timestamp,
    total_ms: Option<i64>,
    peak_mib: Option<i32>,
    here: bool,
    #[db(json)]
    steps: Map<String, Value>,
    #[db(json)]
    packages: Option<BuildPackages>,
}

/// As many of the last builds as the page lists.
const LAST: i64 = 10;

impl SiteBuildSettings {
    /// `None` for a site that is not Laravel PHP. The site has its server.
    /// Only who may change a command reads it, because it can hold a password.
    pub async fn load(site: &Site, server: &Server, can_manage: bool) -> laravel::Result<Option<Self>> {
        if site.runtime != Runtime::Php {
            return Ok(None);
        }
        let own = site
            .build_commands
            .as_ref()
            .map(|own| (**own).clone())
            .unwrap_or_default();
        let memory = Memory::of(server.id).await?;
        let found = build_frontends::found(site).await?;
        let has_frontend = found.as_ref().is_some_and(|found| found.builds);
        let refusal = build_settings::refusal(server, site.runtime, has_frontend);
        let composer = match &refusal {
            Some(_) => None,
            None => Some(BuildComposer::of(
                server_composers::of(server.id).await?.as_ref(),
                server_composers::newest().await.as_deref(),
            )),
        };
        let last = last_builds(site.id, server.id).await?;
        // A build that went well knows more than a rule, but only about its own server.
        let worked = last.iter().any(LastBuild::made_a_frontend_here);
        let too_small = |library| build_memory::too_small(server, memory, library).filter(|_| !worked);
        Ok(Some(Self {
            builds_on: site.builds_on,
            refusal,
            frontend_refusal: server_builds::cannot_build(server, true),
            too_small: too_small(None),
            too_small_for_heavy: too_small(Some(build_memory::HEAVY[0])),
            commands: Commands {
                install: Command::of(own.install, Some(INSTALL), can_manage),
                before_live: Command::of(own.before_live, None, can_manage),
                after_live: Command::of(own.after_live, None, can_manage),
            },
            frontend: SiteFrontend::of(found.as_ref(), &own.frontend, can_manage)
                .filter(|_| found.is_some() || server_builds::builds_here(site)),
            has_composer_auth: site.composer_auth.is_some(),
            memory: BuildMemory {
                limit_mib: memory.limit(site.build_memory_mib, has_frontend),
                suggested_mib: memory.suggested(has_frontend),
                custom: site.build_memory_mib.is_some(),
                peak_mib: build_memory::highest_peak(site.id).await?,
                free_mib: memory.free,
            },
            waiting_push: site.next_push.as_ref().map(|push| NextPush {
                sha: push.sha.clone(),
                message: push.message.lines().next().unwrap_or_default().to_owned(),
                unsure_since: push.unsure_since,
            }),
            tries_first: deployments::tries_first(server, site),
            composer,
            last,
        }))
    }
}

async fn last_builds(site_id: u64, server_id: u64) -> laravel::Result<Vec<LastBuild>> {
    let (site_id, server_id) = (i64::try_from(site_id)?, i64::try_from(server_id)?);
    let rows: Vec<LastRow> = db::query!(
        "SELECT deployments.public_id AS deployment_id, releases.sha, builds.state, builds.created_at AS at,
            round(extract(epoch FROM builds.finished_at - builds.sent_at) * 1000)::bigint AS total_ms,
            builds.peak_mib, builds.packages, builds.server_id IS NOT DISTINCT FROM {server_id} AS here,
            COALESCE((
                SELECT jsonb_object_agg(steps.key, steps.duration_ms) FROM deployment_steps AS steps
                WHERE steps.deployment_id = builds.deployment_id AND steps.position <= 0 AND steps.status = 'ok'
            ), '{{}}'::jsonb) AS steps
         -- See `newest_of`.
         FROM (SELECT * FROM site_builds WHERE site_id BETWEEN {site_id} AND {site_id}
               ORDER BY site_id DESC, id DESC LIMIT {LAST}) AS builds
         JOIN deployments ON deployments.id = builds.deployment_id
         JOIN releases ON releases.id = deployments.release_id
         ORDER BY builds.id DESC"
    )
    .select_as()
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let mut steps = row.steps;
            // Each step is there, also one that did not run.
            for (key, _) in server_builds::BUILD_STEPS {
                steps.entry(key).or_insert(json!(null));
            }
            LastBuild {
                deployment_id: row.deployment_id,
                sha: short_sha(&row.sha).to_owned(),
                state: row.state,
                at: row.at,
                total_ms: row.total_ms,
                peak_mib: row.peak_mib,
                here: row.here,
                packages: kept_packages::used(row.state, row.packages.as_ref()),
                steps,
            }
        })
        .collect())
}
