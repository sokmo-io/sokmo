//! What the PHP of a site can be found by in the list of sites: an extension that somebody added, and
//! whether somebody chose other values than Sokmo's.

use std::collections::HashMap;

use laravel::db::{self, Builder, Json};
use laravel::prelude::*;
use laravel::str::Uuid;
use serde::{Deserialize, Serialize};
use sokmo_engine::php::extensions::{EXTENSIONS, Extension, ExtensionGroup, ExtensionKind};

use crate::actions::php_settings;
use crate::models::{ChosenExtensions, Runtime, Site};

/// `?extension=imagick&php=changed`. An extension that nobody can add is no filter.
#[laravel::query]
pub struct PhpQuery {
    pub extension: Option<String>,
    pub php: Option<PhpValuesAre>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum PhpValuesAre {
    Changed,
    Standard,
}

#[derive(Clone, Copy, Serialize)]
pub struct PhpFilter {
    extension: Option<Named>,
    values: Option<PhpValuesAre>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
struct Named {
    id: &'static str,
    called: &'static str,
    name: &'static str,
    group: ExtensionGroup,
    kind: ExtensionKind,
}

impl From<&'static Extension> for Named {
    fn from(extension: &'static Extension) -> Self {
        Self {
            id: extension.id,
            called: extension.called(),
            name: extension.name,
            group: extension.group,
            kind: extension.kind,
        }
    }
}

impl PhpFilter {
    /// `None` when nothing is asked for.
    pub fn asked_by(query: &PhpQuery) -> Option<Self> {
        let extension = query.extension.as_deref().and_then(Extension::by_id);
        let filter = Self {
            extension: extension.filter(|extension| extension.offered()).map(Named::from),
            values: query.php,
        };
        (filter.extension.is_some() || filter.values.is_some()).then_some(filter)
    }

    pub fn of(&self, mut sites: Builder<Site>) -> Builder<Site> {
        sites = sites.filter(Site::runtime.eq(Runtime::Php));
        if let Some(extension) = self.extension {
            sites = sites.filter(Site::php_extensions.path("on").json_contains(extension.id));
            // As `ChosenExtensions::now` has it.
            if extension.kind == ExtensionKind::Temporary {
                let now = laravel::now().timestamp().as_second();
                sites = sites.filter(db::raw!(
                    "coalesce(extract(epoch FROM (sites.php_extensions->>'until')::timestamptz) > {now}, true)"
                ));
            }
        }
        match self.values {
            Some(PhpValuesAre::Changed) => sites.filter(Site::php_settings.is_not_null()),
            Some(PhpValuesAre::Standard) => sites.filter(Site::php_settings.is_null()),
            None => sites,
        }
    }

    /// Which values differ, for the rows of a list of changed ones.
    pub fn changed(&self, sites: &[Site]) -> HashMap<Uuid, Vec<String>> {
        if self.values != Some(PhpValuesAre::Changed) {
            return HashMap::new();
        }
        let names = |site: &Site| (site.public_id, php_settings::chosen_names(site.chosen_php()));
        sites.iter().map(names).collect()
    }
}

/// What the PHP sites of a list differ in.
#[derive(Debug, PartialEq, Serialize)]
pub struct PhpChoices {
    /// Only those that a site has, by name.
    extensions: Vec<Counted>,
    changed: i64,
    standard: i64,
}

#[derive(Debug, PartialEq, Serialize)]
struct Counted {
    #[serde(flatten)]
    extension: Named,
    sites: i64,
}

/// Sites with the same extensions, and either all with changed values or none.
#[derive(db::FromRow)]
struct Alike {
    extensions: Option<Json<ChosenExtensions>>,
    changed: bool,
    sites: i64,
}

impl PhpChoices {
    /// From all sites of the list. `None` without a PHP site.
    pub fn of(sites: &[Site]) -> Option<Self> {
        let php = sites.iter().filter(|site| site.runtime == Runtime::Php);
        Self::count(php.map(|site| Alike {
            extensions: site.php_extensions,
            changed: site.php_settings.is_some(),
            sites: 1,
        }))
    }

    /// The same when only a part of the list was read.
    pub async fn load(team_id: u64, project_id: Option<u64>) -> laravel::Result<Option<Self>> {
        let team_id = i64::try_from(team_id)?;
        let project_id = project_id.map(i64::try_from).transpose()?;
        let alike = db::query!(
            "SELECT php_extensions AS extensions, php_settings IS NOT NULL AS changed, count(*) AS sites FROM sites
             WHERE team_id = {team_id} AND runtime = 'php' AND project_id = coalesce({project_id}::bigint, project_id)
             GROUP BY 1, 2"
        )
        .select_as::<Alike>()
        .await?;
        Ok(Self::count(alike))
    }

    fn count(all: impl IntoIterator<Item = Alike>) -> Option<Self> {
        let (mut with, mut changed, mut standard) = (HashMap::new(), 0, 0);
        for alike in all {
            *(if alike.changed { &mut changed } else { &mut standard }) += alike.sites;
            for extension in alike.extensions.iter().flat_map(|chosen| chosen.now().on.iter()) {
                *with.entry(extension.id).or_insert(0) += alike.sites;
            }
        }
        let mut extensions: Vec<_> = EXTENSIONS
            .iter()
            .filter_map(|extension| {
                Some(Counted {
                    sites: *with.get(extension.id)?,
                    extension: extension.into(),
                })
            })
            .collect();
        extensions.sort_by_key(|one| one.extension.name.to_lowercase());
        (changed + standard > 0).then_some(Self {
            extensions,
            changed,
            standard,
        })
    }
}
