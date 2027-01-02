use laravel::model::model;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

/// A push to the repository of a site, and what Sokmo decided about it for this site. Nothing of what people wrote is
/// in it, and no person. See [`crate::actions::push_history`].
#[model(table = "site_pushes")]
pub struct SitePush {
    pub id: u64,
    pub site_id: u64,
    /// The `X-GitHub-Delivery` id of the message.
    pub delivery_id: String,
    /// The branch, or the tag beside [`PushDecision::Tag`].
    pub ref_name: String,
    /// A push that deletes has no commit.
    pub sha: Option<String>,
    pub decision: PushDecision,
    pub received_at: Timestamp,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum PushDecision {
    /// The site keeps the commit until its server builds it.
    Taken,
    OtherBranch,
    BranchDeleted,
    Tag,
    /// The deploy comes with the build, and not with the push.
    GithubBuilds,
    /// A newer push was there first.
    Older,
    /// The site has this commit already, or it waits.
    Known,
    Removing,
    /// Something that Sokmo saved for the site could not be read.
    Unreadable,
    /// Only a newer panel knows the language of the site.
    SiteUnknown,
    /// Only a newer panel knows it. It is never saved.
    #[serde(other)]
    Unknown,
}
