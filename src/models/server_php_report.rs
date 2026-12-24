use laravel::db::Json;
use laravel::model::model;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use sokmo_engine::known::Known;
use sokmo_engine::php::extensions::{Extension, PhpExtensions};
use sokmo_engine::php::{PhpVersion, SiteExtensions, VersionExtensions};

use crate::models::Site;

/// The PHP extensions of a server, from the agent's last answer. See [`crate::actions::php_extensions`].
#[model]
pub struct ServerPhpReport {
    pub id: u64,
    pub server_id: u64,
    pub extensions: Json<ExtensionReport>,
    /// When every site was last compared with the server, by the panel's clock.
    pub answered_at: Timestamp,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionReport {
    /// What each version of the package source has.
    pub versions: Known<VersionExtensions>,
    pub sites: Known<SiteExtensions>,
}

impl ExtensionReport {
    pub fn of(&self, version: PhpVersion) -> Option<&VersionExtensions> {
        self.versions.iter().find(|one| one.version == version)
    }

    /// Those of a site that PHP does not load.
    pub fn failing(&self, site: &Site) -> &[String] {
        let on = site.chosen_extensions().on;
        // What the server said about other extensions than these says nothing any more.
        let known = self.sites.iter().find(|one| one.site == site.id && one.on == on);
        known.map(|one| one.failing.as_slice()).unwrap_or_default()
    }

    /// Those that the server neither has nor can install for a version. Nothing while that is not known.
    pub fn lacking(&self, extensions: PhpExtensions, version: PhpVersion) -> Vec<&'static Extension> {
        let Some(known) = self.of(version) else {
            return Vec::new();
        };
        extensions
            .iter()
            .filter(|extension| !known.available.iter().any(|id| id == extension.id))
            .collect()
    }
}
