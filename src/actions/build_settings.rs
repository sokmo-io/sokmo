//! Where a site is built and how. A change is for the next build, and touches nothing before.

use laravel::db::{self, Json};
use laravel::model::update;
use laravel::validation::{Sometimes, invalid};
use serde_json::json;
use sokmo_engine::build::{BUILD_AGENT, INSTALL, LEAST_MEMORY, is_command, is_sign_in};

use super::build_memory::Memory;
use super::frontend_choice::{self, FrontendChanges};
use super::log_sources;
use super::php_versions::how_the_agent_comes;
use super::server_builds;
use crate::models::{AuditLog, BuildCommands, BuildsOn, FoundFrontend, Runtime, Server, Site, User};
use crate::services::github::GitHub;

pub const ONLY_PHP: &str = "Only a Laravel PHP site can build on its server.";

/// What a person changes. A `null` goes back to what Sokmo suggests, or removes the sign-in.
#[derive(Default)]
pub struct Changes {
    pub builds_on: Option<BuildsOn>,
    pub memory_mib: Sometimes<Option<u32>>,
    pub install: Sometimes<Option<String>>,
    pub before_live: Sometimes<Option<String>>,
    pub after_live: Sometimes<Option<String>>,
    /// What Composer reads from `COMPOSER_AUTH`.
    pub composer_auth: Sometimes<Option<String>>,
    pub frontend: FrontendChanges,
}

/// Why the site cannot be built on its server.
pub fn refusal(server: &Server, runtime: Runtime, frontend: bool) -> Option<String> {
    if runtime != Runtime::Php {
        return Some(ONLY_PHP.to_owned());
    }
    server_builds::cannot_build(server, frontend)
}

/// What a site has after its changes.
struct Next {
    memory_mib: Option<i32>,
    commands: Option<BuildCommands>,
    composer_auth: Option<String>,
    /// The Diary has only what changed, because a command can hold a password.
    changed: Vec<&'static str>,
}

fn decide(
    server: &Server,
    site: &Site,
    changes: Changes,
    found: Option<&FoundFrontend>,
    memory: Memory,
) -> laravel::Result<Next> {
    let mut changed = Vec::new();
    let mut memory_mib = site.build_memory_mib;
    if let Some(wanted) = changes.memory_mib.present() {
        if let Some(wanted) = *wanted
            && let Some(reason) = beyond(server, memory, wanted)
        {
            invalid!(memory_mib => reason);
        }
        memory_mib = wanted.map(i32::try_from).transpose()?;
        if memory_mib != site.build_memory_mib {
            changed.push("the memory of a build");
        }
    }

    let had = site
        .build_commands
        .as_ref()
        .map(|own| (**own).clone())
        .unwrap_or_default();
    let own = BuildCommands {
        install: match command(&changes.install, &had.install) {
            Ok(install) => install.filter(|text| text != INSTALL),
            Err(reason) => invalid!(install => reason),
        },
        before_live: match command(&changes.before_live, &had.before_live) {
            Ok(before_live) => before_live,
            Err(reason) => invalid!(before_live => reason),
        },
        after_live: match command(&changes.after_live, &had.after_live) {
            Ok(after_live) => after_live,
            Err(reason) => invalid!(after_live => reason),
        },
        frontend: changes.frontend.on(&had.frontend, found)?,
    };
    let new = |own: &Option<String>, had: &Option<String>| own.is_some() && own != had;
    if (new(&own.before_live, &had.before_live) || new(&own.after_live, &had.after_live))
        && !log_sources::has_agent(server, BUILD_AGENT)
    {
        let (major, minor, patch) = BUILD_AGENT;
        invalid!(build => format!(
            "{} needs sokmo-agent {major}.{minor}.{patch} to run your own command. {}",
            server.name,
            how_the_agent_comes(server)
        ));
    }
    for (is_new, name) in [
        (own.install != had.install, "the build command"),
        (own.before_live != had.before_live, "the command before going live"),
        (own.after_live != had.after_live, "the command after going live"),
    ] {
        if is_new {
            changed.push(name);
        }
    }
    changed.extend(frontend_choice::changed(&had.frontend, &own.frontend));

    let had_sign_in = site.composer_auth.as_deref().cloned();
    let mut sign_in = had_sign_in.clone();
    if let Some(wanted) = changes.composer_auth.present() {
        sign_in = match wanted {
            None => None,
            Some(text) => match one_line(text) {
                Some(text) => Some(text),
                None => invalid!(composer_auth => "Paste the whole auth.json of Composer, as valid JSON."),
            },
        };
        if sign_in != had_sign_in {
            changed.push("the sign-in for packages");
        }
    }
    Ok(Next {
        memory_mib,
        commands: (!own.is_empty()).then_some(own),
        composer_auth: sign_in,
        changed,
    })
}

pub async fn save(user: &User, site: &Site, changes: Changes) -> laravel::Result<Site> {
    super::site_move::check(site, "build").await?;
    let (mut read, mut asked) = (None, None);
    if changes.builds_on == Some(BuildsOn::Server) && site.builds_on != BuildsOn::Server && site.runtime == Runtime::Php
    {
        let app = laravel::resolve::<GitHub>().await?.for_a_server(site).await;
        if let Some(reason) = app.refusal {
            invalid!(build => reason);
        }
        read = app.frontend;
        asked = Some((site.branch.clone(), site.repository.clone()));
    }
    let memory = Memory::of(site.server_id).await?;
    // In a box, because each layer around the change would have room for a whole site on its stack.
    let saved = Box::pin(db::transaction(async |_| {
        let server = Server::query().lock_for_update().find_or_fail(site.server_id).await?;
        let mut site = Site::query().lock_for_update().find_or_fail(site.id).await?;
        crate::actions::site_move::check(&site, "build").await?;
        if site.server_id != server.id {
            invalid!(build => "The site moved to another server. Reload the page and save again.");
        }
        if site.runtime != Runtime::Php {
            invalid!(build => ONLY_PHP);
        }
        // The answer was about the code from before.
        if asked
            .is_some_and(|(branch, repository)| (branch, repository) != (site.branch.clone(), site.repository.clone()))
        {
            invalid!(build => "The branch of this site changed just now, so nothing was saved. Save again.");
        }
        let found = read.or_else(|| site.frontend_found.as_deref().cloned());
        let from = site.builds_on;
        let builds_on = changes.builds_on.unwrap_or(from);
        if builds_on == BuildsOn::Unknown {
            invalid!(build => BuildsOn::UNKNOWN);
        }
        if builds_on != from
            && builds_on == BuildsOn::Server
            && let Some(reason) = refusal(&server, site.runtime, found.as_ref().is_some_and(|found| found.builds))
        {
            invalid!(build => reason);
        }

        let next = decide(&server, &site, changes, found.as_ref(), memory)?;
        if next.changed.is_empty() && builds_on == from {
            return Ok(Box::new(site));
        }

        update!(site {
            builds_on,
            build_memory_mib: next.memory_mib,
            build_commands: next.commands,
            composer_auth: next.composer_auth,
            frontend_found: found.map(Json),
            // What GitHub Actions made while the server built stays where it is.
            builds_since: if builds_on == from {
                site.builds_since
            } else {
                laravel::now().timestamp()
            },
        })
        .await?;
        let meta = json!({
            "to": (builds_on != from).then_some(builds_on),
            "changed": next.changed,
        });
        AuditLog::for_team(user, site.team_id, "site.build", &site.domain, "succeeded", Some(meta)).await?;
        Ok(Box::new(site))
    }))
    .await?;
    // GitHub Actions builds the push that waits, when it builds the site from now on.
    if !server_builds::builds_here(&saved) {
        Box::pin(server_builds::go_on(saved.id)).await;
        return Site::find_or_fail(saved.id).await;
    }
    Ok(*saved)
}

/// Why a build cannot have that much memory on this server.
pub fn beyond(server: &Server, memory: Memory, wanted: u32) -> Option<String> {
    let most = memory.most();
    if wanted < LEAST_MEMORY {
        return Some(format!("A build needs at least {LEAST_MEMORY} MB."));
    }
    (wanted > most).then(|| format!("{} can give a build at most {most} MB.", server.name))
}

/// The command after the change, or why it cannot be one.
pub(super) fn command(
    change: &Sometimes<Option<String>>,
    had: &Option<String>,
) -> Result<Option<String>, &'static str> {
    let Some(wanted) = change.present() else {
        return Ok(had.clone());
    };
    // A browser sends the lines of a text field with two characters at their end.
    let text = wanted.as_deref().unwrap_or_default().replace("\r\n", "\n");
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if !is_command(text) {
        return Err("Use at most 4,096 characters of plain text.");
    }
    Ok(Some(text.to_owned()))
}

/// `auth.json` has many lines, and the agent takes one.
fn one_line(text: &str) -> Option<String> {
    let sign_in: serde_json::Value = serde_json::from_str(text).ok()?;
    let text = sign_in.to_string();
    is_sign_in(&text).then_some(text)
}
