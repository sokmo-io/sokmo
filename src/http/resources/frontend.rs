//! What builds the frontend of a site on its server, as the Build page shows it.

use serde::Serialize;
use sokmo_engine::build::PackageManager;

use crate::actions::build_frontends::{MANAGERS, Plan, lock_file};
use crate::models::{AskedNode, FoundFrontend, FrontendChoice};
use crate::services::recognise::Library;
use crate::services::recognise::node::{NODE_LINES, NodeLine};

#[derive(Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SiteFrontend {
    /// Nobody knows whether there is one, because GitHub did not say it.
    Unread,
    Found(Box<Built>),
}

#[derive(Serialize)]
pub struct Built {
    library: Option<Library>,
    node: Node,
    manager: Manager,
    /// What each of them would do with this code.
    managers: Vec<ManagerCommands>,
    /// Only who may change a command reads it, because it can hold a password.
    install: OwnCommand,
    build: OwnCommand,
}

#[derive(Serialize)]
struct Node {
    choice: Option<String>,
    automatic: String,
    asked: Option<AskedNode>,
    /// No version is what the code asks for.
    unmet: bool,
    lines: &'static [NodeLine],
}

#[derive(Serialize)]
struct Manager {
    choice: Option<PackageManager>,
    automatic: PackageManager,
    /// The file that names it.
    file: Option<String>,
}

#[derive(Serialize)]
struct ManagerCommands {
    name: PackageManager,
    /// Its lock file in this code.
    lock: Option<&'static str>,
    /// The lock file that it would write.
    writes: &'static str,
    install: &'static str,
    build: &'static str,
}

#[derive(Serialize)]
struct OwnCommand {
    value: Option<String>,
    custom: bool,
}

impl OwnCommand {
    fn of(own: Option<&String>, shown: bool) -> Self {
        Self {
            custom: own.is_some(),
            value: own.filter(|_| shown).cloned(),
        }
    }
}

impl SiteFrontend {
    /// `None` for an app without one.
    pub fn of(found: Option<&FoundFrontend>, choice: &FrontendChoice, shown: bool) -> Option<Self> {
        let Some(found) = found else {
            return Some(Self::Unread);
        };
        let plan = Plan::new(found, choice);
        found.builds.then(|| {
            Self::Found(Box::new(Built {
                library: found.library,
                node: Node {
                    choice: choice.node.clone(),
                    automatic: plan.automatic_node().version,
                    asked: found.node.clone(),
                    unmet: plan.no_such_node(),
                    lines: &NODE_LINES,
                },
                manager: Manager {
                    choice: choice.manager,
                    automatic: plan.automatic_manager(),
                    file: found.manager.as_ref().map(|named| named.file.clone()),
                },
                managers: MANAGERS
                    .into_iter()
                    .map(|name| ManagerCommands {
                        name,
                        lock: found.lock_of(name),
                        writes: lock_file(name),
                        install: plan.install_with(name),
                        build: name.build(),
                    })
                    .collect(),
                install: OwnCommand::of(choice.install.as_ref(), shown),
                build: OwnCommand::of(choice.build.as_ref(), shown),
            }))
        })
    }
}
