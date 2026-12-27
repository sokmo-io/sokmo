//! Whether a server can build the app of a repository, and with what.

use serde::Serialize;
use sokmo_engine::build::PackageManager;

use super::Detection;
use crate::actions::build_frontends::Plan;
use crate::models::{FoundFrontend, FrontendChoice, Runtime};
use crate::services::recognise::Library;

pub const ONLY_THE_TOP: &str = "For now, a server can only build an app at the top of its repository.";

#[derive(Default, Serialize)]
pub struct ServerBuild {
    pub possible: bool,
    /// Why not.
    pub reason: Option<&'static str>,
    /// What builds the frontend, for an app that has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frontend: Option<BuiltFrontend>,
}

/// A frontend in a few words, before the site is there.
#[derive(Serialize)]
pub struct BuiltFrontend {
    pub library: Option<Library>,
    pub node: String,
    pub manager: PackageManager,
}

/// The app of a site, before its server builds it.
#[derive(Default)]
pub struct ForAServer {
    /// Why a server cannot build it.
    pub refusal: Option<&'static str>,
    pub frontend: Option<FoundFrontend>,
}

impl BuiltFrontend {
    fn of(found: &FoundFrontend) -> Option<Self> {
        let nothing = FrontendChoice::default();
        let plan = Plan::new(found, &nothing);
        found.builds.then(|| Self {
            library: found.library,
            node: plan.node(),
            manager: plan.manager(),
        })
    }
}

impl ServerBuild {
    pub(super) fn of(at_the_top: bool, detected: &Detection) -> Self {
        let laravel = detected.runtime == Some(Runtime::Php);
        let reason = match &detected.project {
            None => "Sokmo could not read the repository.",
            _ if !laravel => "Only a Laravel PHP app can be built on its server.",
            _ if !at_the_top => ONLY_THE_TOP,
            Some(project) if project.unread.iter().any(|file| file == "package.json") => {
                "Sokmo could not read package.json, so it does not know whether the app needs Node.js."
            }
            Some(project) => {
                return Self {
                    possible: true,
                    reason: None,
                    frontend: project.assets.as_ref().and_then(BuiltFrontend::of),
                };
            }
        };
        Self {
            reason: Some(reason),
            ..Self::default()
        }
    }
}
