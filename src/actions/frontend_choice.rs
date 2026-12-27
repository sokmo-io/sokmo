//! What somebody chooses for the frontend of a site, in place of what the code says.

use laravel::validation::{Sometimes, invalid};
use sokmo_engine::build::PackageManager;

use super::build_frontends::Plan;
use super::build_settings::command;
use crate::models::{FoundFrontend, FrontendChoice};
use crate::services::recognise::node::NODE_LINES;

/// A `null` goes back to what the code says.
#[derive(Default)]
pub struct FrontendChanges {
    pub node: Sometimes<Option<String>>,
    pub manager: Sometimes<Option<PackageManager>>,
    pub install: Sometimes<Option<String>>,
    pub build: Sometimes<Option<String>>,
}

impl FrontendChanges {
    pub fn on(self, had: &FrontendChoice, found: Option<&FoundFrontend>) -> laravel::Result<FrontendChoice> {
        let node = match self.node.present() {
            Some(Some(wanted)) if NODE_LINES.iter().all(|line| line.version != wanted) => {
                let [newest, middle, oldest] = NODE_LINES.map(|line| line.version);
                invalid!(node => format!("Choose Node.js {newest}, {middle} or {oldest}."));
            }
            Some(wanted) => wanted.clone(),
            None => had.node.clone(),
        };
        let mut choice = FrontendChoice {
            node,
            manager: self.manager.present().copied().unwrap_or(had.manager),
            install: match command(&self.install, &had.install) {
                Ok(install) => install,
                Err(reason) => invalid!(frontend_install => reason),
            },
            build: match command(&self.build, &had.build) {
                Ok(build) => build,
                Err(reason) => invalid!(frontend_build => reason),
            },
        };
        // What Sokmo fills in is no choice: it follows the code from now on. One that nobody sent stays as it is.
        if let Some(found) = found {
            let plan = Plan::new(found, &choice);
            let manager = plan.manager();
            let (install, build) = (plan.install_with(manager), manager.build());
            choice.install = choice
                .install
                .filter(|own| own != install || self.install.present().is_none());
            choice.build = choice
                .build
                .filter(|own| own != build || self.build.present().is_none());
        }
        Ok(choice)
    }
}

/// What the Diary says about a change. It never has a command, because one can hold a password.
pub fn changed(had: &FrontendChoice, now: &FrontendChoice) -> Vec<&'static str> {
    [
        (had.node != now.node, "the Node.js version"),
        (had.manager != now.manager, "the package manager"),
        (had.install != now.install, "the command for the JavaScript packages"),
        (had.build != now.build, "the command for the frontend"),
    ]
    .into_iter()
    .filter_map(|(is_new, name)| is_new.then_some(name))
    .collect()
}
