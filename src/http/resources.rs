//! Response structs shared by several pages, one module for each subject. Pages get these, never
//! whole models.

mod backups;
mod deployments;
mod diary;
mod frontend;
mod metrics;
mod projects;
mod servers;
mod sites;

pub use backups::*;
pub use deployments::release_sha;
pub(crate) use deployments::{DeploymentRow, DeploymentWait, failed_after_live_steps};
pub(crate) use diary::is_about_a_site;
pub use diary::{AuditDetail, AuditTarget, DiaryEntry};
pub use frontend::SiteFrontend;
pub use metrics::*;
pub use projects::ProjectRef;
pub use servers::{HostedSite, ServerCard};
pub use sites::*;
pub(crate) use sites::{response_ms, show_unchecked};
