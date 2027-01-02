//! Why a deploy does not start, in the words that a person reads.

/// The site already has a deploy queued or running; only one runs at a time...
#[derive(Debug, thiserror::Error)]
pub enum SiteBusy {
    #[error("{0}")]
    Moving(String),
    #[error("A deploy, setup or command is in progress for this site. Wait for it to finish.")]
    Work,
    #[error("The database of this site is being switched. Try again when that is done.")]
    Switch,
    #[error(
        "Sokmo does not know which database this site uses. Check PostgreSQL, then look at the restore under Backups."
    )]
    SwitchUnknown,
    #[error("This version of Sokmo cannot read an unfinished restore of this site. Update Sokmo, then deploy again.")]
    RestoreUnknown,
}

/// The site has no release yet and its first setup is not done, so a deploy has nothing to run on.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct NotSetUp(pub(super) &'static str);

/// This one would put old code back. The newer build is live, or was before somebody went back, or is on its way.
#[derive(Debug, thiserror::Error)]
#[error("A newer build was deployed already, or is on its way. To deploy this one, start its run again on GitHub.")]
pub struct NewerBuildLive;

/// The site changed after the caller had read it, so a build of GitHub is not for it any more.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct NotForThisSite(pub &'static str);

impl NotForThisSite {
    pub const SERVER_BUILDS: &str = "The server of the site builds it now.";
    pub const OTHER_BRANCH: &str = "The site deploys another branch now.";
}

/// The server did not say yet which release is live, so Deploy now offers no new build. A saved build does not say when
/// its run began, so nobody can compare it with what is perhaps live.
#[derive(Debug, thiserror::Error)]
#[error(
    "Sokmo is still asking the server which release is live, so it does not know yet whether the newest build is newer. \
     Try again in a few minutes, or choose a release under Deployments."
)]
pub struct LiveUnknown;

/// The server of the site built what went live, and nobody knows whether this run began before that.
#[derive(Debug, thiserror::Error)]
#[error(
    "This may be older than what the server built last, because its start time is missing. Press Deploy now to deploy \
     it."
)]
pub struct AgeUnknown;

/// Somebody chose another branch while a person looked at this build. Or the panel found the build by asking, and
/// meanwhile somebody deployed it or went back.
#[derive(Debug, thiserror::Error)]
#[error("Somebody chose another release or branch after this build.")]
pub struct NoLongerWanted;
