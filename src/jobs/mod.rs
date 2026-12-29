mod ask_databases;
mod build_site;
mod change_composer;
mod change_database_password;
mod change_main_domain;
mod change_site_php;
mod change_site_redis;
mod check_live_release;
mod check_sites;
mod check_status_domain;
mod clear_leftovers;
mod collect_server_metrics;
mod connect_server_pair;
mod copy_panel;
mod create_droplet;
mod delete_old_backups;
mod deploy_workflow_run;
mod fetch_favicon;
mod follow_backup;
mod install_database;
mod look_at_security;
mod look_for_builds;
mod move_restore;
mod note_deploy_changes;
mod note_failed_build;
mod provision_server;
mod push_environment;
mod read_release;
mod remove_site;
mod revoke_database_access;
mod run_deployment;
mod seal_backups;
mod server_upkeep;
pub(crate) mod set_up_site;
mod start_backup;
mod start_panel_update;
mod switch_server_agent;
mod sync_site_keys;
mod tell_about_rescue;
mod tidy_panel_copies;
mod tune_server;

pub use ask_databases::AskDatabases;
pub use build_site::BuildSite;
pub use change_composer::ChangeComposer;
pub use change_database_password::ChangeDatabasePassword;
pub use change_main_domain::ChangeMainDomain;
pub use change_site_php::ChangeSitePhp;
pub use change_site_redis::ChangeSiteRedis;
pub use check_live_release::CheckLiveRelease;
pub use check_sites::CheckSites;
pub use check_status_domain::CheckStatusDomain;
pub use clear_leftovers::ClearLeftovers;
pub use collect_server_metrics::CollectServerMetrics;
pub use connect_server_pair::ConnectServerPair;
pub use copy_panel::CopyPanel;
pub use create_droplet::CreateDroplet;
pub use delete_old_backups::DeleteOldBackups;
pub use deploy_workflow_run::DeployWorkflowRun;
pub use fetch_favicon::FetchFavicon;
pub use follow_backup::FollowBackup;
pub use install_database::InstallDatabase;
pub use look_at_security::LookAtSecurity;
pub use look_for_builds::LookForBuilds;
pub use move_restore::MoveRestore;
pub use note_deploy_changes::NoteDeployChanges;
pub use note_failed_build::NoteFailedBuild;
pub use provision_server::ProvisionServer;
pub(crate) use push_environment::Applied;
pub use push_environment::PushEnvironment;
pub use read_release::{ReadLiveCode, ReadRelease};
pub use remove_site::RemoveSite;
pub use revoke_database_access::RevokeDatabaseAccess;
pub use run_deployment::RunDeployment;
pub use seal_backups::SealBackups;
pub use server_upkeep::ServerUpkeep;
pub use set_up_site::SetUpSite;
pub use start_backup::StartBackup;
pub use start_panel_update::StartPanelUpdate;
pub use switch_server_agent::SwitchServerAgent;
pub use sync_site_keys::SyncSiteKeys;
pub use tell_about_rescue::TellAboutRescue;
pub use tidy_panel_copies::TidyPanelCopies;
pub use tune_server::TuneServer;

/// A lost message must not keep a backup or restore waiting. The claim guards the work itself.
const BACKUP_UNIQUE_MINUTES: i64 = 2;

#[cfg(test)]
mod tests {
    use super::*;
    use laravel::queue::Job;
    use laravel::testing::prelude::*;

    #[laravel::test(app = crate::testing::in_memory)]
    async fn a_unique_lock_left_without_a_message_allows_another_try_soon(app: Application) -> laravel::Result<()> {
        let queue = laravel::queue::fake();
        let send = async || {
            StartBackup { backup_id: 7 }.dispatch().await?;
            FollowBackup { backup_id: 8 }.dispatch().await?;
            MoveRestore { restore_id: 9 }.dispatch().await?;
            Ok::<_, laravel::Error>(())
        };

        send().await?;
        app.travel(1.minute());
        send().await?;
        queue.assert_pushed_times::<StartBackup>(1);
        queue.assert_pushed_times::<FollowBackup>(1);
        queue.assert_pushed_times::<MoveRestore>(1);

        app.travel(1.minute());
        send().await?;
        queue.assert_pushed_times::<StartBackup>(2);
        queue.assert_pushed_times::<FollowBackup>(2);
        queue.assert_pushed_times::<MoveRestore>(2);
        Ok(())
    }

    #[test]
    fn github_retries_outlast_server_setup_without_expiring_in_the_queue() {
        let options = DeployWorkflowRun::options();
        assert!(options.retry_for.is_none());
        assert!(options.tries.is_some_and(|tries| tries > 360));
        assert_eq!(options.max_errors, Some(3));
    }

    #[test]
    fn live_release_checks_have_one_attempt_with_time_for_a_restart() {
        let options = CheckLiveRelease::options();
        assert_eq!(options.tries, Some(1));
        // The web process and the workers, and two looks of 8 seconds. A server that is away costs one look.
        let needed = 2 * sokmo_engine::UNIT_RESTART_TIMEOUT.as_secs() + 16;
        assert!(options.timeout.is_some_and(|timeout| timeout.as_secs() > needed));
    }

    #[test]
    fn jobs_that_look_again_have_a_try_for_each_look_and_none_after_an_error() {
        for (job, looks) in [
            (FollowBackup::options(), follow_backup::LOOKS),
            (MoveRestore::options(), move_restore::LOOKS),
        ] {
            assert_eq!((job.tries, job.max_errors), (Some(looks), Some(1)));
        }
    }

    #[test]
    fn site_actions_server_maintenance_and_polling_have_dedicated_queues() {
        for job in [
            BuildSite::options(),
            ChangeComposer::options(),
            ChangeDatabasePassword::options(),
            ConnectServerPair::options(),
            CreateDroplet::options(),
            DeployWorkflowRun::options(),
            InstallDatabase::options(),
            PushEnvironment::options(),
            RemoveSite::options(),
            RevokeDatabaseAccess::options(),
            RunDeployment::options(),
            SetUpSite::options(),
            SyncSiteKeys::options(),
            TuneServer::options(),
        ] {
            assert_eq!(job.queue, Some("high"));
        }
        for job in [
            CopyPanel::options(),
            ProvisionServer::options(),
            SwitchServerAgent::options(),
            ServerUpkeep::options(),
        ] {
            assert_eq!(job.queue, Some("maintenance"));
        }
        for job in [
            CheckLiveRelease::options(),
            ClearLeftovers::options(),
            CollectServerMetrics::options(),
            CheckSites::options(),
            CheckStatusDomain::options(),
            DeleteOldBackups::options(),
            FetchFavicon::options(),
            FollowBackup::options(),
            MoveRestore::options(),
            NoteDeployChanges::options(),
            NoteFailedBuild::options(),
            SealBackups::options(),
            StartBackup::options(),
            StartPanelUpdate::options(),
            TidyPanelCopies::options(),
        ] {
            assert_eq!(job.queue, Some("background"));
        }
    }
}
