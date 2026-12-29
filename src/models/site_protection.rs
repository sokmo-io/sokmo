//! What the panel keeps about the protection of a site. See `docs/decisions/0033-protection.md`.

use std::collections::BTreeMap;

use laravel::Enum;
use laravel::db::Json;
use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};
use sokmo_engine::protection::{Check, Hour, Mode, Protection};

use crate::models::Site;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ProtectionMode {
    #[default]
    Off,
    Watch,
    On,
}

impl ProtectionMode {
    pub fn engine(self) -> Mode {
        match self {
            Self::Off => Mode::Off,
            Self::Watch => Mode::Watch,
            Self::On => Mode::On,
        }
    }
}

/// Why a request is refused: the engine's [`Check`], for forms and rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ProtectionCheck {
    Wordpress,
    SecretFiles,
    DatabaseTools,
    SignIn,
    Site,
    Uploads,
}

impl ProtectionCheck {
    pub fn engine(self) -> Check {
        match self {
            Self::Wordpress => Check::Wordpress,
            Self::SecretFiles => Check::SecretFiles,
            Self::DatabaseTools => Check::DatabaseTools,
            Self::SignIn => Check::SignIn,
            Self::Site => Check::Site,
            Self::Uploads => Check::Uploads,
        }
    }
}

/// Why a person has to look at it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ProtectionNeed {
    /// A limit, or the check of files, refuses far more than usual.
    Alert,
    /// Watch is over, and a limit would have refused somebody, or a file would have been.
    Look,
    /// Watch is over, and it found only scanners.
    Ready,
}

/// What somebody chose, or where every site starts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProtectionSettings {
    pub scanners: bool,
    /// The switch over both limits.
    pub limits: bool,
    pub sign_in: SignInSettings,
    pub site: WholeSiteSettings,
    pub uploads: UploadSettings,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SignInSettings {
    pub on: bool,
    pub path: String,
    pub per_minute: u32,
    /// Somebody turned protection on while it was open whether one address is an office. Until that is
    /// answered, this limit refuses nobody.
    pub only_watches: bool,
    /// Somebody has answered it for this Watch.
    pub answered: bool,
}

impl SignInSettings {
    pub fn answer(&mut self) {
        self.only_watches = false;
        self.answered = true;
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WholeSiteSettings {
    pub on: bool,
    pub per_minute: u32,
}

/// What happens with the files of visitors.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UploadSettings {
    /// The switch over both.
    pub on: bool,
    /// PHP looks at a file before the app gets it.
    pub arrive: bool,
    /// Files below `/storage` open without scripts.
    pub open: bool,
}

impl Default for UploadSettings {
    fn default() -> Self {
        Self {
            on: true,
            arrive: true,
            open: true,
        }
    }
}

impl Default for ProtectionSettings {
    fn default() -> Self {
        Self {
            scanners: true,
            limits: true,
            sign_in: SignInSettings::default(),
            site: WholeSiteSettings::default(),
            uploads: UploadSettings::default(),
        }
    }
}

impl Default for SignInSettings {
    fn default() -> Self {
        Self {
            on: true,
            path: "/login".into(),
            per_minute: 5,
            only_watches: false,
            answered: false,
        }
    }
}

impl Default for WholeSiteSettings {
    fn default() -> Self {
        Self {
            on: true,
            per_minute: 300,
        }
    }
}

/// Since when its server refuses, and not only counts. It begins when the server took it, which can be long
/// after somebody chose it. Until when it only counted stays, also after Off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RefusesSince {
    pages: Option<Timestamp>,
    sign_in: Option<Timestamp>,
    site: Option<Timestamp>,
    uploads: Option<Timestamp>,
    watched_until: Option<Timestamp>,
    /// The sign-in limit can also count alone.
    sign_in_watched_until: Option<Timestamp>,
}

impl RefusesSince {
    pub fn of(&self, check: Check) -> Option<Timestamp> {
        match check {
            Check::SignIn => self.sign_in,
            Check::Site => self.site,
            Check::Uploads => self.uploads,
            _ => self.pages,
        }
    }

    pub fn counted_until(&self, check: Check) -> Option<Timestamp> {
        let alone = self.sign_in_watched_until.filter(|_| check == Check::SignIn);
        self.watched_until.max(alone)
    }

    /// The server took `sent` now, and had `had`. A time stays until somebody chooses another mode. Without
    /// that, nothing goes back to counting only: not when a limit is off for a while, nor when it is sent
    /// once more.
    pub fn after(
        &self,
        had: Option<&Protection>,
        sent: &Protection,
        chosen: Option<Timestamp>,
        now: Timestamp,
    ) -> Self {
        let watched = had.is_some_and(|had| had.mode == Mode::Watch);
        let alone = had
            .and_then(|had| had.sign_in.as_ref())
            .is_some_and(|limit| limit.only_watches);
        let counted = Self {
            watched_until: if watched { Some(now) } else { self.watched_until },
            sign_in_watched_until: if alone { Some(now) } else { self.sign_in_watched_until },
            ..Self::default()
        };
        if sent.mode != Mode::On {
            return counted;
        }
        let since = |known: Option<Timestamp>, refuses: bool| {
            let known = known.filter(|at| chosen.is_none_or(|chosen| *at >= chosen));
            known.or(refuses.then_some(now))
        };
        Self {
            pages: since(self.pages, !sent.pages.is_empty()),
            sign_in: since(
                self.sign_in,
                sent.sign_in.as_ref().is_some_and(|limit| !limit.only_watches),
            ),
            site: since(self.site, sent.site.is_some()),
            uploads: since(self.uploads, sent.checks_uploads()),
            ..counted
        }
    }
}

/// What the code of a release says about the pages that scanners ask for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveCode {
    pub release_id: u64,
    /// The major version of Laravel in its `composer.lock`. `None` when nothing says it, and from before Sokmo kept it.
    #[serde(default)]
    pub laravel_major: Option<u32>,
    /// The kinds that the app has itself. `None` when Sokmo cannot tell for this app.
    pub pages: Option<Vec<Check>>,
    /// Its forms are made with Livewire.
    pub livewire: bool,
    /// It has Laravel Horizon. `None` when Sokmo cannot tell, and from before Sokmo kept it here.
    #[serde(default)]
    pub horizon: Option<bool>,
}

/// A check that refuses far more than usual. It stays here until a whole day was calm, so that it is told once.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtectionAlert {
    pub check: Check,
    pub since: Timestamp,
    pub refused: u64,
    /// At least so many.
    pub addresses: u64,
    /// What it was in the days before.
    pub before: u64,
    pub before_days: u64,
    /// The start of the last hour that was too much.
    pub last: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum AllowedWhat {
    Address,
    Path,
    Pages,
}

/// Somebody or something that a check lets through.
#[model(route_key = "public_id")]
pub struct SiteProtectionAllowance {
    pub id: u64,
    /// The ID in URLs: a version 7 UUID the database assigns.
    #[default]
    pub public_id: Uuid,
    pub site_id: u64,
    pub what: AllowedWhat,
    /// An address in its normal form, a path, or the kind of pages.
    pub value: String,
    /// The check that lets it through.
    pub check_name: ProtectionCheck,
    /// Who allowed it. The name stays when the person leaves.
    pub by_name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Site>,
}

/// One day of a site, in UTC: numbers for each hour, by its start in seconds since 1970.
#[model]
pub struct SiteProtectionDay {
    pub id: u64,
    pub site_id: u64,
    pub day: Date,
    pub hours: Json<BTreeMap<u64, Hour>>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Site>,
}
