use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::time::Timestamp;

use crate::models::Site;

#[model]
pub struct Release {
    pub id: u64,
    pub site_id: u64,
    pub sha: String,
    /// The artifact that names the folder. Older folders are named by commit alone.
    pub build_id: Option<u64>,
    /// Built on the site's own server. GitHub has no artifact of it, and `build_id` is that of the
    /// [`SiteBuild`](crate::models::SiteBuild).
    #[default]
    pub built_here: bool,
    /// Newer code was live or on its way when GitHub had it ready, so only a person chooses it. Or somebody had its
    /// server build an older commit again.
    #[default]
    #[serde(skip)]
    pub outdated: bool,
    pub kept_position: Option<i32>,
    pub message: String,
    /// The branch it was built from, when known.
    pub branch: Option<String>,
    pub artifact_size_bytes: Option<i64>,
    pub path: String,
    /// The GitHub App installation, workflow run and artifact the release was built by, when known...
    pub github_installation_id: Option<u64>,
    pub github_run_id: Option<u64>,
    pub github_artifact_id: Option<u64>,
    /// The artifact zip's SHA-256 in lowercase hex, as GitHub recorded it. See [`artifact_digest`].
    pub artifact_digest: Option<String>,
    /// What compiled it, such as `Go 1.27.1`, once a deploy has read it from the build.
    pub built_with: Option<String>,
    /// When its run on GitHub began, when known. Only says which values the build can have. The order of releases is
    /// that of `created_at`.
    #[serde(skip)]
    pub built_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Site>,
}

impl Release {
    /// GitHub has no copy of what a server built, so without its folder only a new build brings it back.
    pub fn is_gone(&self) -> bool {
        self.built_here && self.kept_position.is_none()
    }

    pub fn folder(&self) -> String {
        sokmo_engine::target::release_folder(&self.sha, self.build_id)
    }

    pub async fn for_artifact(
        site: &Site,
        sha: &str,
        message: &str,
        installation_id: u64,
        run_id: u64,
        began: Option<Timestamp>,
        artifact: &sokmo_github::Artifact,
    ) -> laravel::Result<Self> {
        let folder = sokmo_engine::target::release_folder(sha, Some(artifact.id));
        let uploaded = || artifact.created_at.as_deref()?.parse().ok();
        Release::first_or_create(
            Release::site_id.eq(site.id) & Release::sha.eq(sha) & Release::build_id.eq(artifact.id),
            create!(Release {
                path: format!("{}/releases/{folder}", site.base_dir()),
                message,
                branch: Some(site.branch.as_str()),
                github_installation_id: Some(installation_id),
                github_run_id: Some(run_id),
                built_at: began.or_else(uploaded),
                github_artifact_id: Some(artifact.id),
                artifact_digest: artifact_digest(artifact),
                artifact_size_bytes: i64::try_from(artifact.size_in_bytes).ok(),
                ..
            }),
        )
        .await
    }

    /// The name of the release's Actions artifact, as `ops/github-actions` uploads it...
    pub fn artifact_name(&self) -> String {
        format!("sokmo-{}", self.sha)
    }

    /// The seven-character form shown everywhere in the panel...
    pub fn short_sha(&self) -> &str {
        short_sha(&self.sha)
    }
}

pub fn short_sha(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

#[factory(Release)]
pub struct ReleaseFactory;

impl ReleaseFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Release> {
        let sha: String = (0..40)
            .filter_map(|_| char::from_digit(fake.number(0u32..=15), 16))
            .collect();

        create!(Release {
            site: Site::factory(),
            path: format!("releases/{sha}"),
            sha,
            message: fake.sentence(),
            artifact_size_bytes: fake.number(8_000_000..=40_000_000),
        })
    }
}

/// The lowercase hex SHA-256 in an artifact's `sha256:<hex>` digest, or `None` when GitHub gave none or
/// it is not a SHA-256.
pub fn artifact_digest(artifact: &sokmo_github::Artifact) -> Option<String> {
    let hex = artifact
        .digest
        .as_deref()?
        .strip_prefix("sha256:")?
        .to_ascii_lowercase();
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then_some(hex)
}
