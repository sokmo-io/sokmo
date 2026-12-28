//! Whether the app of a site may be running. Every step of a change asks here.

use crate::models::Site;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Live {
    /// No deploy has worked yet, so no app has the settings or a job.
    Nothing,
    /// The app of this release runs, and a restart gives it new settings.
    Release(u64),
    /// A deploy was cut off, or the app still runs from an older folder. A restart may miss it.
    Unknown,
}

impl Live {
    pub(super) fn of(site: &Site) -> Self {
        if site.release_unknown() || site.running_release.is_some() {
            return Self::Unknown;
        }
        site.current_release_id.map_or(Self::Nothing, Self::Release)
    }

    /// Why no setting can change now.
    pub(super) fn refusal(self) -> Option<String> {
        (self == Self::Unknown).then(|| {
            "Sokmo does not know now which release of this site runs, so it could not tell whether the app has the new \
             settings. Nothing was changed. Deploy the site, or wait until Sokmo has found out."
                .to_owned()
        })
    }
}
