use laravel::db::Json;
use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use sokmo_engine::protection::Check;

use crate::models::{Release, Site};

/// What the app of a site asked for at its last deploy, read from the repository. One row a site.
#[model]
pub struct SiteAppReading {
    pub id: u64,
    pub site_id: u64,
    pub release_id: u64,
    pub facts: Json<AppFacts>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Site>,
    #[belongs_to]
    pub release: BelongsTo<Release>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppFacts {
    /// The major version of Laravel in `composer.lock`. `None` when nothing says it.
    #[serde(default)]
    pub laravel_major: Option<u32>,
    /// Only for Laravel PHP.
    pub php: Option<AskedPhp>,
    /// The app has jobs for a queue.
    pub jobs: bool,
    /// The release before had none.
    pub jobs_began: bool,
    /// Pages that it has itself, although mostly scanners ask for them. `None` in a reading from before
    /// Sokmo looked at them.
    #[serde(default)]
    pub pages: Option<Vec<Check>>,
    /// Its forms are made with Livewire.
    #[serde(default)]
    pub livewire: bool,
    /// It has Horizon, the dashboard of Laravel for a queue in Redis.
    #[serde(default)]
    pub horizon: bool,
    /// Whether a Rust app is built with Redis. `None` for every other app, and in a reading from before Sokmo looked.
    #[serde(default)]
    pub built_with_redis: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskedPhp {
    /// Such as `^8.5`.
    pub asked: Option<String>,
    /// The best version that the app accepts. `None` when Sokmo has none.
    pub suggested: Option<String>,
    pub refused: Vec<RefusedPhp>,
    /// `None` in a reading from before Sokmo looked at them.
    #[serde(default)]
    pub extensions: Option<AskedExtensions>,
}

/// The PHP extensions that an app asks for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskedExtensions {
    pub list: Vec<AskedExtension>,
    /// Whether `composer.lock` told what its packages ask for.
    pub packages: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskedExtension {
    /// As Composer calls it, without `ext-`.
    pub name: String,
    /// The first few that ask for it. `composer.json` is the app itself.
    pub by: Vec<String>,
    /// How many others ask for it.
    pub more: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefusedPhp {
    pub version: String,
    /// The package that does not accept it. `None` when the app itself does not.
    pub blocked_by: Option<String>,
}
