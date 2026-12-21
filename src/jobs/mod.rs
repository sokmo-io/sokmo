mod check_sites;
mod collect_server_metrics;
mod deploy_workflow_run;
mod fetch_favicon;
mod provision_server;
mod push_environment;
mod remove_site;
mod run_deployment;
mod server_upkeep;
mod set_up_site;
mod switch_server_agent;

pub use check_sites::CheckSites;
pub use collect_server_metrics::CollectServerMetrics;
pub use deploy_workflow_run::DeployWorkflowRun;
pub use fetch_favicon::FetchFavicon;
pub use provision_server::ProvisionServer;
pub use push_environment::PushEnvironment;
pub use remove_site::RemoveSite;
pub use run_deployment::RunDeployment;
pub use server_upkeep::ServerUpkeep;
pub use set_up_site::SetUpSite;
pub use switch_server_agent::SwitchServerAgent;

#[cfg(test)]
mod tests {
    use super::*;
    use laravel::queue::Job;

    #[test]
    fn user_actions_and_scheduled_polls_have_dedicated_queues() {
        for job in [
            DeployWorkflowRun::options(),
            ProvisionServer::options(),
            PushEnvironment::options(),
            RemoveSite::options(),
            RunDeployment::options(),
            SetUpSite::options(),
            SwitchServerAgent::options(),
        ] {
            assert_eq!(job.queue, Some("high"));
        }
        for job in [
            CollectServerMetrics::options(),
            ServerUpkeep::options(),
            CheckSites::options(),
            FetchFavicon::options(),
        ] {
            assert_eq!(job.queue, Some("background"));
        }
    }
}
