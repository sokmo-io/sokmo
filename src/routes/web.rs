use laravel::auth::{Authenticate, RedirectIfAuthenticated};
use laravel::http::middleware::{LimitBody, LimitUploads, Throttle, Timeout};
use laravel::prelude::*;
use laravel::rate_limit::Limit;
use laravel::time::ToSpan;

use crate::http::handlers::server_new_sites;
use crate::http::handlers::{
    access_tokens, account_rescues, agents, audit_logs, backup_downloads, backup_keys, backup_plans, backup_runs,
    backups, confirmations, connected_services, connections, deployment_builds, deployments, digitalocean_accounts,
    droplets, first_runs, found_programs, github_pushes, github_settings, invitations, oauth, overview, owner_setup,
    panel_releases, panel_updates, passkey_sessions, passkeys, project_hints, projects, remembered_devices, search,
    server_agents, server_checks, server_composers, server_databases, server_host_keys, server_log_streams,
    server_logs, server_maintenance, server_metric_limits, server_pairs, server_projects, server_provisions,
    server_root_keys, server_security, server_tunings, server_visitors, servers, sessions, settings, site_app_keys,
    site_backups, site_builds, site_database_logins, site_database_passwords, site_database_people, site_deployments,
    site_environments, site_favicons, site_log_streams, site_logs, site_projects, site_queue, site_restarts,
    site_rollbacks, site_setups, site_sources, site_ssh_keys, site_storage, sites, sokmo_before, ssh_keys,
    storage_connection_tests, storage_connections, team_invitations, team_members, team_switches, teams, two_factor,
    two_factor_challenges,
};
use crate::http::handlers::{
    incident_notes, incidents, local_server, status_page_domain_checks, status_page_publications, status_pages,
};
use crate::http::handlers::{notification_channel_tests, notification_channels, notification_settings};
use crate::http::handlers::{outage_reactions, panel_copies, panel_heartbeats, restore_tests, restores};
use crate::http::handlers::{
    site_arrivals, site_asked_names, site_branches, site_domains, site_first_builds, site_health_paths,
    site_main_domain, site_php, site_php_leftovers, site_protections, site_redis,
};
use crate::http::middleware::require_confirmation;

/// The form says when another page has the address, also a draft of another team, so nobody tries very many.
/// A person who saves the same page again and again stays far below it.
fn few_addresses() -> Throttle {
    Throttle::per_minute(20).bucket("status-pages")
}

/// Looking at a pasted `.env` and saving it share one limit, because both say whether a value is the
/// current one. A person who moves an app does it a few times.
fn few_imports() -> Throttle {
    Throttle::per_minute(10)
        .and(Limit::per_hour(60))
        .bucket("environment-import")
}

/// Its removal asks to confirm, so it stands with the others that do.
fn redis_of_a_site(route: &mut Router) {
    route
        .middleware(Throttle::per_minute(10).bucket("site-redis"))
        .group(|route| {
            route.post("/sites/{site}/redis", site_redis::store);
            route.put("/sites/{site}/redis", site_redis::update);
            route.put("/sites/{site}/redis/places", site_redis::place);
        });
}

fn few_login_changes() -> Throttle {
    Throttle::per_minute(10).bucket("site-database-people")
}

// Each one restarts the app.
fn database_password_routes(route: &mut Router) {
    let limit = Throttle::per_minute(3)
        .and(Limit::per_hour(20))
        .bucket("database-password");
    route.middleware(limit).group(|route| {
        route.post("/sites/{site}/database/password", site_database_passwords::store);
        route.post(
            "/sites/{site}/database/password/{change}/retry",
            site_database_passwords::retries::store,
        );
    });
}

fn database_login_routes(route: &mut Router) {
    route.middleware(few_login_changes()).group(|route| {
        route.post(
            "/sites/{site}/database/logins/{site_database_login}/check",
            site_database_people::checks::store,
        );
        route.delete(
            "/sites/{site}/database/logins/{site_database_login}",
            site_database_people::destroy,
        );
    });
}

fn github_routes(route: &mut Router) {
    route.get("/github", github_settings::show);
    route.patch("/github/webhook", github_pushes::update);
    route
        .get("/sites/{site}/pushes", github_pushes::show)
        .middleware(Throttle::per_minute(60).bucket("github-pushes"));
    // Existing GitHub Apps have these two addresses saved.
    route.get("/settings/github/callback", github_settings::callback);
    route.get("/settings/github/installed", github_settings::installed);
}

fn sign_in_changes(route: &mut Router) {
    // Each has its own count, so that one never stops the other halfway.
    let few = |name| Throttle::per_minute(5).and(Limit::per_hour(20)).bucket(name);
    route
        .post("/settings/two-factor/recovery-codes", two_factor::recovery_codes::store)
        .middleware(few("recovery-codes"));
    route.middleware(few("passkey-management")).group(|route| {
        route.post("/settings/security/passkeys", passkeys::store);
        route.patch("/settings/security/passkeys/{passkey}", passkeys::update);
    });
}

pub fn routes(route: &mut Router) {
    route.middleware(RedirectIfAuthenticated).group(|route| {
        route.post("/setup/link", owner_setup::links::store);
        route.get("/setup", owner_setup::create);
        route.post("/setup", owner_setup::store);
        route.get("/login", sessions::create);
        route.post("/login", sessions::store);
        route
            .post("/login/passkey/options", passkey_sessions::create)
            .middleware(Throttle::per_minute(10).bucket("passkey-options"));
        route
            .post("/login/passkey", passkey_sessions::store)
            .middleware(Throttle::per_minute(5).bucket("passkey-login"));
        route.get("/two-factor-challenge", two_factor_challenges::create);
        route.post("/two-factor-challenge", two_factor_challenges::store);
    });

    // The link of `sokmo:rescue`, signed in or not.
    route
        .middleware((oauth::no_store, oauth::no_framing))
        .middleware(Throttle::per_minute(30).and(Limit::per_hour(120)).bucket("rescue"))
        .group(|route| {
            route.get("/rescue", account_rescues::show);
            route.post("/rescue", account_rescues::store);
            route.post("/rescue/link", account_rescues::links::store);
        });

    // For people with and without an account, signed in or not.
    route
        .middleware(Throttle::per_minute(30).bucket("invitations"))
        .group(|route| {
            route.get("/invitation", invitations::show);
            route.post("/invitation", invitations::store);
            route.post("/invitation/link", invitations::links::store);
            route.post("/invitation/account", invitations::accounts::store);
            route.put("/invitation/account", invitations::accounts::update);
            route.delete("/invitation/account", invitations::accounts::destroy);
            route.post("/invitation/code", invitations::codes::store);
            route.post("/invitation/replacement", invitations::replacements::store);
            route.delete("/invitation/session", invitations::sessions::destroy);
        });

    route.middleware(Authenticate).group(|route| {
        route.get("/no-team", teams::missing::show);
        route.post("/logout", sessions::destroy);
        route.post("/confirm", confirmations::store);
        route
            .post("/confirm/passkey/options", confirmations::passkey::create)
            .middleware(Throttle::per_minute(10).bucket("passkey-options"));
        route
            .post("/confirm/passkey", confirmations::passkey::store)
            .middleware(Throttle::per_minute(5).bucket("passkey-confirm"));

        // Sensitive actions: each asks to confirm it's you when the last time is too long ago. The
        // check comes first, so an unconfirmed try does not use up a limit. Three more ask elsewhere:
        // allowing an app in oauth::authorizations, keeping backups for a shorter time in
        // backup_plans, and removing a sign-in method, which always wants the password.
        route.middleware(require_confirmation).group(|route| {
            route.delete("/servers/{server}", servers::destroy);
            route
                .middleware(Throttle::per_minute(10).bucket("droplets"))
                .group(|route| {
                    route.post("/servers/droplets", droplets::store);
                    route.post("/servers/{server}/droplet", droplets::retries::store);
                    route.post("/server-pairs", server_pairs::store);
                    route.put("/digitalocean", digitalocean_accounts::update);
                });
            route.delete("/digitalocean", digitalocean_accounts::destroy);
            route
                .post("/servers/{server}/root-keys", server_root_keys::store)
                .middleware(Throttle::per_minute(10).bucket("server-root-keys"));
            route
                .post("/servers/{server}/root-keys/claim", server_root_keys::claims::store)
                .middleware(Throttle::per_minute(10).bucket("server-root-keys"));
            route.delete("/sites/{site}", sites::destroy);
            route
                .delete("/sites/{site}/redis", site_redis::destroy)
                .middleware(Throttle::per_minute(10).bucket("site-redis"));
            route
                .post("/sites/{site}/ssh-keys", site_ssh_keys::store)
                .middleware(Throttle::per_minute(30).bucket("site-ssh-keys"));
            route.post("/sites/{site}/environment", site_environments::update);
            route
                .post("/sites/{site}/environment/import", site_environments::imports::store)
                .middleware(few_imports());
            route.post("/sites/{site}/environment/reveal", site_environments::reveals::store);
            route.post("/sites/{site}/database/login", site_database_logins::store);
            route
                .post("/sites/{site}/database/logins", site_database_people::store)
                .middleware(few_login_changes());
            database_password_routes(route);
            route.post("/sites/{site}/environment/settings", site_environments::settings::store);
            route.post("/agents/tokens", access_tokens::store);
            route
                .post("/backups/key", backup_keys::store)
                .middleware(Throttle::per_minute(10).bucket("backup-keys"));
            route
                .post("/backups/recovery-file", panel_copies::files::store)
                .middleware(Throttle::per_minute(10).bucket("backup-keys"));
            route
                .post("/sites/{site}/app-key/file", site_app_keys::files::store)
                .middleware(Throttle::per_minute(10).bucket("app-key-files"));
            route.delete("/backups/{backup}", backups::destroy);
            route.post("/restores/{backup_restore}/switch", restores::switches::store);
            route.delete("/restores/{backup_restore}", restores::destroy);
            route
                .middleware(Throttle::per_minute(10).bucket("team-invitations"))
                .group(|route| {
                    route.post("/settings/team/invitations", team_invitations::store);
                    route.post(
                        "/settings/team/invitations/{team_invitation}/link",
                        team_invitations::links::store,
                    );
                });
            route.put("/settings/team/members/{member}", team_members::update);
            route.delete("/settings/team/members/{member}", team_members::destroy);
            route.post("/settings/ssh-keys", ssh_keys::store);
            route.post("/settings/about/update", panel_updates::store);
            route.post("/settings/two-factor", two_factor::store);
            route.post("/settings/two-factor/continue", two_factor::resume);
            route.post("/settings/two-factor/confirm", two_factor::confirm);
            route
                .post("/settings/security/passkeys/options", passkeys::create)
                .middleware(Throttle::per_minute(5).bucket("passkey-registration"));
            sign_in_changes(route);
        });

        route.get("/", overview::show);
        route
            .get("/search", search::index)
            .without_middleware::<crate::http::middleware::HandleInertiaRequests>();
        route.put("/first-run", first_runs::update);

        for old in ["/settings/storage", "/settings/github", "/settings/notifications"] {
            route.get(old, settings::moved);
        }

        route.get("/projects", projects::index);
        route.post("/projects", projects::store);
        route.get("/projects/{project}", projects::show);
        route.put("/projects/{project}", projects::update);
        route.delete("/projects/{project}", projects::destroy);
        route.delete("/project-hint", project_hints::destroy);
        route.put("/server-projects", server_projects::update);
        route.put("/site-projects", site_projects::update);
        route.post("/teams", teams::store);
        route.post("/teams/{team}/switch", team_switches::store);

        route.get("/servers", servers::index);
        route.get("/servers/create", servers::create);
        route.get("/servers/create/digitalocean", droplets::create);
        route.post("/servers/local", local_server::store);
        route.post("/servers/connect", connections::store);
        route.post("/servers/{server}/connect", connections::update);
        route.post("/servers/{server}/connect/confirm", connections::confirmations::store);
        route.post("/servers/{server}/found", found_programs::store);
        route.delete("/servers/{server}/found", found_programs::destroy);
        route.post("/servers/{server}/reconnect", sokmo_before::store);
        route.post("/servers", servers::store);
        route.get("/servers/security", server_security::index);
        route.get("/servers/{server}/{tab?}", servers::show);
        route
            .post("/servers/{server}/tuning", server_tunings::store)
            .middleware(Throttle::per_minute(10).bucket("server-tunings"));
        route
            .post("/servers/{server}/security/looks", server_security::looks::store)
            .middleware(Throttle::per_minute(4).bucket("server-security"));
        route
            .post(
                "/servers/{server}/security/acceptances",
                server_security::acceptances::store,
            )
            .middleware(Throttle::per_minute(30).bucket("server-security-acceptances"));
        route.put(
            "/servers/{server}/security/acceptances/{security_acceptance}",
            server_security::acceptances::update,
        );
        route.delete(
            "/servers/{server}/security/acceptances/{security_acceptance}",
            server_security::acceptances::destroy,
        );
        route
            .get("/servers/{server}/logs/lines", server_logs::index)
            .middleware(Throttle::per_minute(60).bucket("server-logs"));
        route
            .get("/servers/{server}/logs/stream", server_log_streams::show)
            .without_middleware::<crate::http::middleware::HandleInertiaRequests>()
            .middleware(Throttle::per_minute(60).bucket("server-log-streams"));
        route.put("/servers/{server}", servers::update);
        route.put("/servers/{server}/metric-limits", server_metric_limits::update);
        route.put("/servers/{server}/new-sites", server_new_sites::update);
        route
            .put("/servers/{server}/visitors", server_visitors::update)
            .middleware(Throttle::per_minute(20).bucket("server-visitors"));
        route
            .post("/servers/{server}/visitors/logos", server_visitors::logos::store)
            .middleware(LimitUploads::megabytes(2))
            .middleware(Throttle::per_minute(20).bucket("server-visitor-logos"));
        route.get("/servers/{server}/visitors/logos/{file}", server_visitors::logos::show);
        route.post("/servers/{server}/agent", server_agents::store);
        route
            .post("/servers/{server}/checks", server_checks::store)
            .middleware(Throttle::per_minute(6).bucket("server-checks"));
        route
            .post("/servers/{server}/maintenance", server_maintenance::store)
            .middleware(Throttle::per_minute(20).bucket("server-maintenance"));
        route
            .put("/servers/{server}/composer", server_composers::update)
            .middleware(Throttle::per_minute(10).bucket("server-composers"));
        route
            .post("/servers/{server}/databases", server_databases::store)
            .middleware(Throttle::per_minute(10).bucket("server-databases"));
        route
            .post(
                "/servers/{server}/databases/{kind}/start",
                server_databases::starts::store,
            )
            .middleware(Throttle::per_minute(10).bucket("server-databases"));
        route.post("/servers/{server}/provision", server_provisions::store);
        // The page asks every five seconds.
        route
            .post("/servers/{server}/sign-in", server_provisions::sign_ins::store)
            .middleware(Throttle::per_minute(30).bucket("server-sign-in"));
        route
            .post(
                "/server-pairs/{server_pair}/connection",
                server_pairs::connections::store,
            )
            .middleware(Throttle::per_minute(10).bucket("server-pairs"));
        route
            .post("/server-pairs/own", server_pairs::own::store)
            .middleware(Throttle::per_minute(10).bucket("own-server-pairs"));
        route
            .post("/servers/{server}/host-key", server_host_keys::store)
            .middleware(Throttle::per_minute(10).bucket("server-host-keys"));
        route.delete("/servers/{server}/host-key", server_host_keys::destroy);

        route.get("/sites", sites::index);
        route.get("/sites/create", sites::create);
        // Each asks GitHub or the name servers. The form asks again while somebody types.
        route
            .get("/sites/create/repositories", site_sources::index)
            .middleware(Throttle::per_minute(60).bucket("repositories"));
        route
            .get("/sites/create/branches", site_sources::branches::index)
            .middleware(Throttle::per_minute(60).bucket("repository-branches"));
        route
            .get("/sites/create/source", site_sources::show)
            .middleware(Throttle::per_minute(30).bucket("repository-files"));
        route
            .get("/sites/create/dns", site_sources::records::show)
            .middleware(Throttle::per_minute(60).bucket("dns-records"));
        route.post("/sites", sites::store);
        // Before the page of one site, whose address could be any word. No site has a word as its ID.
        route.get("/sites/protection", site_protections::index);
        route.get("/sites/{site}/{tab?}", sites::show);
        route
            .get("/sites/{site}/favicon", site_favicons::show)
            .without_middleware::<crate::http::middleware::HandleInertiaRequests>();
        route
            .get("/sites/{site}/logs/lines", site_logs::index)
            .middleware(Throttle::per_minute(60).bucket("site-logs"));
        route
            .get("/sites/{site}/logs/stream", site_log_streams::show)
            .without_middleware::<crate::http::middleware::HandleInertiaRequests>()
            .middleware(Throttle::per_minute(60).bucket("site-log-streams"));
        route.put("/sites/{site}", sites::update);
        route
            .middleware(Throttle::per_minute(30).bucket("site-domain-checks"))
            .group(|route| {
                route.get("/sites/{site}/domains", site_domains::index);
                route.put("/sites/{site}/main-domain", site_main_domain::update);
                route.delete("/sites/{site}/main-domain", site_main_domain::destroy);
                route.put("/sites/{site}/health-path", site_health_paths::update);
            });
        route.put("/sites/{site}/arrival", site_arrivals::update);
        route
            .get("/sites/{site}/protection/seen", site_protections::show)
            .middleware(Throttle::per_minute(30).bucket("site-protection-seen"));
        route
            .middleware(Throttle::per_minute(10).bucket("site-protection"))
            .group(|route| {
                route.put("/sites/{site}/protection", site_protections::update);
                route.post("/sites/{site}/protection/allowed", site_protections::allowed::store);
                route.delete(
                    "/sites/{site}/protection/allowed/{site_protection_allowance}",
                    site_protections::allowed::destroy,
                );
            });
        route.post("/sites/{site}/domains", site_domains::store);
        route.put("/sites/{site}/domains/{name}", site_domains::update);
        route.delete("/sites/{site}/domains/{name}", site_domains::destroy);
        route
            .get("/sites/{site}/php-version", site_php::index)
            .middleware(Throttle::per_minute(30).bucket("repository-files"));
        route
            .middleware(Throttle::per_minute(10).bucket("site-php"))
            .group(|route| {
                route.put("/sites/{site}/php-version", site_php::update);
                route.put("/sites/{site}/php-settings", site_php::choose);
                route.put("/sites/{site}/php-extensions", site_php::extend);
                route.delete("/sites/{site}/php-leftover", site_php_leftovers::destroy);
            });
        redis_of_a_site(route);
        database_login_routes(route);
        route
            .put("/sites/{site}/build", site_builds::update)
            .middleware(Throttle::per_minute(20).bucket("site-builds"));
        route
            .get("/sites/{site}/branch", site_branches::show)
            .middleware(Throttle::per_minute(60).bucket("repository-branches"));
        route.put("/sites/{site}/branch", site_branches::update);
        route
            .get("/sites/{site}/first-build", site_first_builds::show)
            .middleware(Throttle::per_minute(30).bucket("first-builds"));
        route
            .get("/sites/{site}/environment/asked", site_asked_names::index)
            .middleware(Throttle::per_minute(30).bucket("repository-files"));
        route
            .get("/sites/{site}/deploy", site_deployments::show)
            .middleware(Throttle::per_minute(60).bucket("deploy-previews"));
        route
            .get("/sites/{site}/deploy/domain", site_deployments::domain::show)
            .middleware(Throttle::per_minute(60).bucket("deploy-domains"));
        route
            .post("/sites/{site}/deploy", site_deployments::store)
            .middleware(Throttle::per_minute(60).bucket("site-deploys"));
        route.get("/sites/{site}/rollback", site_rollbacks::show);
        route.post("/sites/{site}/rollback", site_rollbacks::store);
        route.post("/sites/{site}/queue", site_queue::store);
        route
            .post("/sites/{site}/restart", site_restarts::store)
            // A worker finishes its job first, and there can be two programs.
            .middleware(Timeout::after(7.minutes()));
        route.post("/sites/{site}/setup", site_setups::store);
        route
            .delete("/sites/{site}/ssh-keys/{ssh_key}", site_ssh_keys::destroy)
            .middleware(Throttle::per_minute(30).bucket("site-ssh-keys"));
        route.post(
            "/sites/{site}/environment/apply",
            site_environments::applications::store,
        );
        route
            .post(
                "/sites/{site}/environment/import/preview",
                site_environments::imports::previews::store,
            )
            .middleware(few_imports());
        route.post("/sites/{site}/storage", site_storage::store);
        route
            .post("/sites/{site}/app-key", site_app_keys::store)
            .middleware(Throttle::per_minute(10).bucket("site-app-keys"));
        route.post("/sites/{site}/app-key/keep", site_app_keys::kept::store);

        route
            .post("/sites/{site}/backups", site_backups::store)
            .middleware(Throttle::per_minute(10).bucket("site-backups"));

        route
            .post("/sites/{site}/restore-tests", restore_tests::store)
            .middleware(Throttle::per_minute(10).bucket("restores"));

        route.get("/backups", backups::index);
        route.put("/backup-plans", backup_plans::update);
        route
            .middleware(Throttle::per_minute(10).bucket("panel-copies"))
            .group(|route| {
                route.put("/backups/panel", panel_copies::update);
                route.post("/backups/panel", panel_copies::store);
            });
        route
            .middleware(Throttle::per_minute(10).bucket("backup-files"))
            .group(|route| {
                route.put("/backups/key", backup_keys::update);
                route.put("/backups/recovery-file", panel_copies::files::update);
            });
        route
            .post("/backups/{backup}/download", backup_downloads::store)
            .middleware(Throttle::per_minute(20).bucket("backup-downloads"));
        route.delete("/backups/{backup}/run", backup_runs::destroy);
        route
            .post("/backups/{backup}/restore", restores::store)
            .middleware(Throttle::per_minute(10).bucket("restores"));
        route.delete("/restores/{backup_restore}/run", restores::runs::destroy);
        route.delete("/restores/{backup_restore}/switch", restores::switches::destroy);

        route.get("/deployments", deployments::index);
        route.get("/deployments/{deployment}", deployments::show);
        route
            .middleware(Throttle::per_minute(20).bucket("deployment-builds"))
            .group(|route| {
                route.post("/deployments/{deployment}/build", deployment_builds::store);
                route.delete("/deployments/{deployment}/build", deployment_builds::destroy);
            });

        route.middleware((oauth::no_store, oauth::no_framing)).group(|route| {
            // A person opens this page once for each app they connect.
            let few = || {
                Throttle::per_minute(30)
                    .and(Limit::per_hour(120))
                    .bucket("oauth-authorize")
            };
            route
                .get("/oauth/authorize", oauth::authorizations::create)
                .middleware(few());
            route
                .post("/oauth/authorize", oauth::authorizations::store)
                .middleware(few());
            route.get("/oauth/allowed", oauth::allowed::show);
            route.post("/oauth/allowed", oauth::allowed::store);
        });
        route.get("/connections", connected_services::index);
        route.get("/agents", agents::index);
        route.delete("/agents/grants/{o_auth_grant}", oauth::grants::destroy);
        route.delete("/agents/tokens/{access_token}", access_tokens::destroy);

        // An open tab asks 4 times a minute, and typing a search a few times more.
        route
            .get("/audit", audit_logs::index)
            .middleware(Throttle::per_minute(120).bucket("audit"));

        route.get("/settings", settings::index);
        route.get("/settings/profile", settings::show);
        route.patch("/settings/profile", settings::update);
        route.get("/settings/appearance", settings::appearance::show);
        route
            .put("/settings/appearance", settings::appearance::update)
            .middleware(LimitBody::bytes(32 * 1024))
            .middleware(Throttle::per_minute(120).bucket("appearance"));
        route.get("/settings/about", settings::about::show);
        route
            .get("/settings/about/update", panel_updates::show)
            .without_middleware::<crate::http::middleware::HandleInertiaRequests>();
        route.delete("/settings/about/update", panel_updates::destroy);
        route
            .post("/settings/about/checks", panel_releases::store)
            .middleware(Throttle::per_minute(5).bucket("panel-releases"));
        route.put("/settings/about/checks", panel_releases::update);
        route.post("/settings/about/dismissals", panel_releases::dismissals::store);
        route.get("/settings/team", teams::show);
        route.delete(
            "/settings/team/invitations/{team_invitation}",
            team_invitations::destroy,
        );
        route.delete("/settings/team/membership", team_members::own::destroy);
        route.get("/settings/security", two_factor::show);
        route.delete(
            "/settings/security/devices/{remembered_device}",
            remembered_devices::destroy,
        );
        route.delete("/settings/security/sessions", remembered_devices::everywhere::destroy);
        // These ask for the current password themselves, so guesses are limited here.
        route
            .middleware(
                Throttle::per_minute(5)
                    .and(Limit::per_hour(20))
                    .bucket("password-check"),
            )
            .group(|route| {
                route.put("/settings/password", settings::password::update);
                route.delete("/settings/two-factor", two_factor::destroy);
                route.delete("/settings/security/passkeys/{passkey}", passkeys::destroy);
            });

        route.get("/settings/ssh-keys", ssh_keys::index);
        route.delete("/settings/ssh-keys/{ssh_key}", ssh_keys::destroy);

        route.get("/storage", storage_connections::index);
        route
            .middleware(Throttle::per_minute(10).bucket("storage-connections"))
            .group(|route| {
                route.post("/storage", storage_connections::store);
                route.put("/storage/{storage_connection}", storage_connections::update);
                route.post("/storage/{storage_connection}/test", storage_connection_tests::store);
            });
        route.delete("/storage/{storage_connection}", storage_connections::destroy);

        github_routes(route);

        route.get("/notifications", notification_settings::show);
        route.post("/notifications/channels", notification_channels::store);
        route.patch("/notifications/channels/{channel}", notification_channels::update);
        route.delete("/notifications/channels/{channel}", notification_channels::destroy);
        route
            .post(
                "/notifications/channels/{channel}/test",
                notification_channel_tests::store,
            )
            .middleware(Throttle::per_minute(10).bucket("notification-tests"));
        route.put("/notifications/sign-of-life", panel_heartbeats::update);
        route.delete("/notifications/sign-of-life", panel_heartbeats::destroy);
        route.post("/outages/{outage}/reaction", outage_reactions::store);
        route.delete("/outages/{outage}/reaction", outage_reactions::destroy);

        route.get("/status-pages", status_pages::index);
        route.get("/status-pages/create", status_pages::create);
        route
            .post("/status-pages", status_pages::store)
            .middleware(LimitUploads::megabytes(4))
            .middleware(few_addresses());
        route
            .post("/status-pages/preview", status_pages::previews::store)
            .middleware(Throttle::per_minute(60).bucket("status-page-previews"));
        route
            .post("/status-pages/images/preview", status_pages::images::store)
            .middleware(LimitUploads::megabytes(2))
            .middleware(Throttle::per_minute(20).bucket("status-page-images"));
        route.get("/status-pages/{status_page}", status_pages::show);
        route.get("/status-pages/{status_page}/edit", status_pages::edit);
        route.get("/status-pages/{status_page}/images/{file}", status_pages::images::show);
        route
            .put("/status-pages/{status_page}", status_pages::update)
            .middleware(LimitUploads::megabytes(4))
            .middleware(few_addresses());
        route.delete("/status-pages/{status_page}", status_pages::destroy);
        route.put(
            "/status-pages/{status_page}/publication",
            status_page_publications::update,
        );
        route
            .post(
                "/status-pages/{status_page}/domain/checks",
                status_page_domain_checks::store,
            )
            .middleware(Throttle::per_minute(6).bucket("status-domain-checks"));
        route.post("/status-pages/{status_page}/incidents", incidents::store);
        route.put("/incidents/{site_incident}", incidents::update);
        route.delete("/incidents/{site_incident}", incidents::destroy);
        route
            .post("/incidents/{site_incident}/notes", incident_notes::store)
            .middleware(Throttle::per_minute(20).bucket("incident-notes"));
        route.put(
            "/incidents/{site_incident}/notes/{incident_note}",
            incident_notes::update,
        );
    });

    route.fallback(async || laravel::abort(404));
}
