//! The web server in front of a server's sites, one per server. Everything Sokmo knows about one is
//! behind [`WebServer`]: its files, how they are checked and loaded, and its server-wide settings.
//!
//! To add one, write a module beside `caddy`, add a variant, and let the compiler name the rest. What
//! each must do for visitors is in `docs/decisions/0028-web-servers.md`, and
//! `scripts/test-web-server.sh` checks it on a real server.

use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::arrival::CloudflareNetworks;
use crate::protection::Protection;
use crate::target::SiteTarget;
use crate::visitors::{Question, Reply, VisitorsError};

mod caddy;
mod nginx;
mod protection;

/// The web servers that a server can run. The panel, the agent and the database use the same names.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebServer {
    /// What a job, a record or a server that names none has.
    #[default]
    Caddy,
    /// From nginx.org. See `docs/decisions/0029-nginx.md`.
    Nginx,
}

/// The name is not one of [`WebServer::ALL`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown web server {0:?}")]
pub struct UnknownWebServer(pub String);

impl FromStr for WebServer {
    type Err = UnknownWebServer;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|server| server.as_str() == name)
            .ok_or_else(|| UnknownWebServer(name.into()))
    }
}

impl WebServer {
    /// Every web server.
    pub const ALL: [Self; 2] = [Self::Caddy, Self::Nginx];

    /// The stored name. It is also the key of the steps that set it up.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Caddy => "caddy",
            Self::Nginx => "nginx",
        }
    }

    /// The name for people.
    pub fn name(self) -> &'static str {
        match self {
            Self::Caddy => "Caddy",
            Self::Nginx => "Nginx",
        }
    }

    /// Whether this is the one that a missing name stands for.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The Unix user that reads a PHP site's public files and opens its socket.
    pub fn user(self) -> &'static str {
        match self {
            Self::Caddy => "caddy",
            Self::Nginx => "nginx",
        }
    }

    /// The systemd unit, for `systemctl reload`.
    pub fn unit(self) -> &'static str {
        match self {
            Self::Caddy => "caddy",
            Self::Nginx => "nginx",
        }
    }

    /// The label of the provision step that installs it.
    pub fn install_label(self) -> &'static str {
        match self {
            Self::Caddy => "Install Caddy",
            Self::Nginx => "Install Nginx",
        }
    }

    /// The label of the step that adds a site to it.
    pub fn site_label(self) -> &'static str {
        match self {
            Self::Caddy => "Add the site to Caddy",
            Self::Nginx => "Add the site to Nginx",
        }
    }

    /// The script in `ops/provision/` that installs it.
    pub fn script(self) -> &'static str {
        match self {
            Self::Caddy => "07-caddy.sh",
            Self::Nginx => "07-nginx.sh",
        }
    }

    /// The templates in `ops/templates/` for an app on a port, and for a PHP site.
    pub fn templates(self) -> [&'static str; 2] {
        match self {
            Self::Caddy => ["Caddyfile.site", "Caddyfile.php"],
            Self::Nginx => ["nginx-site.conf", "nginx-php.conf"],
        }
    }

    /// The main configuration file.
    pub fn config(self) -> &'static str {
        match self {
            Self::Caddy => caddy::CONFIG,
            Self::Nginx => nginx::CONFIG,
        }
    }

    /// The folder of the main configuration, and the one with a file for each site.
    pub fn folders(self) -> [&'static str; 2] {
        match self {
            Self::Caddy => caddy::FOLDERS,
            Self::Nginx => nginx::FOLDERS,
        }
    }

    /// Where the file of the site with this slug goes.
    pub fn site_path(self, slug: &str) -> String {
        match self {
            Self::Caddy => caddy::site_path(slug),
            Self::Nginx => nginx::site_path(slug),
        }
    }

    /// The one file with Cloudflare's networks. Every site behind Cloudflare takes it in, so a new list
    /// changes no site.
    pub fn cloudflare_path(self) -> &'static str {
        match self {
            Self::Caddy => caddy::CLOUDFLARE,
            Self::Nginx => nginx::CLOUDFLARE,
        }
    }

    /// That file.
    pub fn cloudflare(self, networks: &CloudflareNetworks) -> String {
        let lines = match self {
            Self::Caddy => caddy::cloudflare(networks),
            Self::Nginx => nginx::cloudflare(networks),
        };
        format!(
            "# Managed by Sokmo: the networks that Cloudflare visits this server from. Edits are overwritten.\n\
             # Only sites behind Cloudflare take this in.\n{lines}"
        )
    }

    /// Whether it can limit how often a visitor comes. Caddy has nothing for that built in.
    pub fn has_limits(self) -> bool {
        match self {
            Self::Caddy => false,
            Self::Nginx => true,
        }
    }

    /// The file that all protected sites share, for a web server that needs one.
    pub fn protection_path(self) -> Option<&'static str> {
        match self {
            Self::Caddy => None,
            Self::Nginx => Some(protection::NGINX_SHARED),
        }
    }

    /// That file. `None` when no site needs it.
    pub fn protection<'a>(
        self,
        sites: impl IntoIterator<Item = &'a Protection>,
        cloudflare: &CloudflareNetworks,
    ) -> Option<String> {
        match self {
            Self::Caddy => None,
            Self::Nginx => protection::nginx_shared(sites, cloudflare),
        }
    }

    /// Where it writes the requests that it refused.
    pub fn refused_path(self) -> &'static str {
        match self {
            Self::Caddy => protection::CADDY_LOG,
            Self::Nginx => protection::NGINX_LOG,
        }
    }

    /// The values that only this web server's site templates have.
    pub(crate) fn site_values(self, site: &SiteTarget) -> Vec<(&'static str, String)> {
        match self {
            Self::Caddy => caddy::site_values(site),
            Self::Nginx => nginx::site_values(site),
        }
    }

    /// Whether visitors wait in the web server while an app on a port restarts. If not, such a site gets
    /// a socket where they do. PHP sites have one with every web server.
    pub fn holds_visitors(self) -> bool {
        match self {
            Self::Caddy => true,
            Self::Nginx => false,
        }
    }

    /// The program and arguments that check the whole configuration without loading it.
    pub fn check(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Self::Caddy => caddy::CHECK,
            Self::Nginx => nginx::CHECK,
        }
    }

    /// The file that answers visitors without a site. With a panel on the same server, Caddy reads
    /// another one, from inside the panel's own.
    pub fn visitors_path(self, panel: bool) -> &'static str {
        match self {
            Self::Caddy if panel => caddy::PANEL_VISITORS,
            Self::Caddy => caddy::VISITORS,
            Self::Nginx => nginx::VISITORS,
        }
    }

    /// That file. `targets` are the hosts that visitors are sent to: one who comes to this server with
    /// such a name gets no answer, or would go round in circles.
    pub(crate) fn visitors(
        self,
        replies: &[(Question, Reply<'_>)],
        targets: &[String],
        panel: Option<u16>,
    ) -> Result<String, VisitorsError> {
        match self {
            Self::Caddy => caddy::visitors(replies, targets, panel),
            Self::Nginx => nginx::visitors(replies, targets, panel),
        }
    }

    /// The main configuration with Sokmo's server-wide settings. Everything else in it stays.
    pub fn tune(self, config: &str) -> Result<Tuned, &'static str> {
        match self {
            Self::Caddy => caddy::tune(config),
            Self::Nginx => nginx::tune(config),
        }
    }
}

/// See [`WebServer::tune`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tuned {
    /// The new main configuration.
    pub config: String,
    /// What was left out, because someone else set it.
    pub warning: Option<&'static str>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_reads_back_and_others_are_refused() {
        for server in WebServer::ALL {
            assert_eq!(server.as_str().parse(), Ok(server));
            assert_eq!(serde_json::to_value(server).unwrap(), server.as_str());
        }
        for name in ["", "Caddy", "caddy ", "Nginx", "apache", "../caddy"] {
            assert_eq!(name.parse::<WebServer>(), Err(UnknownWebServer(name.into())));
            assert!(serde_json::from_value::<WebServer>(name.into()).is_err(), "{name:?}");
        }
    }

    #[test]
    fn every_file_of_a_web_server_is_in_the_folders_the_agent_checks() {
        for server in WebServer::ALL {
            let [main, sites] = server.folders();
            let folder = |path: &str| path.rsplit_once('/').unwrap().0.to_owned();
            assert_eq!(folder(server.config()), main);
            assert_eq!(folder(&server.site_path("shop")), sites);
            assert_eq!(folder(server.visitors_path(false)), sites);
            // Beside the sites it would be loaded as one of them.
            assert_eq!(folder(server.cloudflare_path()), main);
        }
    }
}
