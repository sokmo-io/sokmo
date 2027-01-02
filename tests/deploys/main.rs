//! From a commit to a running release.

#[path = "../support/mod.rs"]
mod support;

mod build_files;
mod build_history;
mod build_settings;
mod build_workflows;
mod deadline;
mod deploy_changes;
mod deploy_once;
mod deployments_index;
mod expire_drafts;
mod failed_builds;
mod first_builds;
mod frontend_builds;
mod frontend_commits;
mod frontend_settings;
mod frontend_values;
mod github;
mod github_pushes;
mod kept_packages;
mod mcp;
mod missed_builds;
mod next_build;
mod push_history;
mod push_history_limits;
mod rare_orders;
mod recovery;
mod run_deployment_job;
mod server_build_claims;
mod server_build_order;
mod server_builds;
mod site_deployments;
mod try_release;
mod unknown_builds;
mod unknown_deploys;
mod unknown_names;
mod unknown_runtime;
