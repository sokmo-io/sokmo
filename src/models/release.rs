use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::time::Timestamp;

use crate::models::Site;

/// How many releases a server keeps; older ones are deleted after a deploy...
pub const RELEASES_KEPT: u64 = 5;

#[model]
pub struct Release {
    pub id: u64,
    pub site_id: u64,
    pub sha: String,
    pub message: String,
    pub artifact_size_bytes: Option<i64>,
    pub path: String,
    /// The GitHub App installation, workflow run and artifact the release was built by, when known...
    pub github_installation_id: Option<u64>,
    pub github_run_id: Option<u64>,
    pub github_artifact_id: Option<u64>,
    /// The artifact zip's SHA-256 in lowercase hex, as GitHub recorded it. See [`artifact_digest`].
    pub artifact_digest: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub site: BelongsTo<Site>,
}

impl Release {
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
