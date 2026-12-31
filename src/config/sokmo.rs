use laravel::config::Section;
use laravel::time::ExactDuration;
use sokmo_engine::DeployOptions;

/// Sokmo's own settings.
#[derive(Debug, Clone, Section)]
pub struct Sokmo {
    /// The email address that new servers give Let's Encrypt (`SOKMO_ACME_EMAIL`)...
    #[env("SOKMO_ACME_EMAIL")]
    pub acme_email: Option<String>,

    /// How long a deploy's health check may keep trying for a `200` before it rolls back...
    #[env("SOKMO_HEALTH_TIMEOUT", seconds, default = 30)]
    pub health_timeout: ExactDuration,

    /// The pause between health check requests, in milliseconds...
    #[env("SOKMO_HEALTH_INTERVAL_MS", default = 2000)]
    pub health_interval_ms: u64,

    /// The panel's public address or addresses (`SOKMO_PANEL_IP`), comma- or space-separated, such
    /// as `198.51.100.7` or `198.51.100.7,2001:db8::/64`. Provisioning passes it to step 6 so
    /// fail2ban never bans the panel. Only for a panel with several addresses, or one that changes: while
    /// it is unset, step 6 takes the address that the server sees the panel come from.
    #[env("SOKMO_PANEL_IP")]
    pub panel_ip: Option<String>,

    /// Whether owners and admins must turn on two-factor sign-in before using the panel
    /// (`SOKMO_REQUIRE_TWO_FACTOR`). On by default: they can change servers, secrets and who has
    /// access. Turn it off only for a panel nobody else can reach.
    #[env("SOKMO_REQUIRE_TWO_FACTOR", default = true)]
    pub require_two_factor: bool,

    /// A panel to look around in, with the example team of `db:seed` (`SOKMO_DEMO`). Everybody who opens it is
    /// that team's owner, nothing can be changed, and no server or site is reached. A panel without the example
    /// team still asks people to sign in. Never for a panel with real servers.
    #[env("SOKMO_DEMO", default = false)]
    pub demo: bool,

    /// The panel runs from the Docker image, which sets this (`SOKMO_DOCKER`). The pages then show the steps for a
    /// container.
    #[env("SOKMO_DOCKER", default = false)]
    pub docker: bool,

    /// More proxies in front of the panel than one on its own machine (`SOKMO_TRUSTED_PROXIES`): addresses or
    /// networks, separated by commas. Sokmo believes what they say about the visitor's address and HTTPS, so name
    /// only proxies that nobody can go around.
    #[env("SOKMO_TRUSTED_PROXIES", default = "")]
    pub trusted_proxies: String,

    /// Alert when `/` or `/home` is at least this full, in percent (`SOKMO_DISK_ALERT_PERCENT`).
    /// Less than 2 GB free alerts too.
    #[env("SOKMO_DISK_ALERT_PERCENT", default = 85)]
    pub disk_alert_percent: u8,

    /// Hosts that show the panel's own network works (`SOKMO_NETWORK_CHECK`), as `host:port`, separated by
    /// commas. Sokmo opens a connection to them only when a server stops answering. One answer is enough.
    /// Set your own on a closed network; empty turns the check off.
    #[env(
        "SOKMO_NETWORK_CHECK",
        default = "github.com:443,1.1.1.1:443,[2606:4700:4700::1111]:443"
    )]
    pub network_check: String,

    /// Lets storage connections use private, loopback and link-local addresses, and plain `http://`
    /// (`SOKMO_STORAGE_ALLOW_PRIVATE_ENDPOINTS`), for storage on your own network. Off by default,
    /// so a team member cannot point the panel at its own network.
    #[env("SOKMO_STORAGE_ALLOW_PRIVATE_ENDPOINTS", default = false)]
    pub allow_private_storage: bool,

    /// Lets servers and sites have an address in a private network (`SOKMO_PRIVATE_SERVERS`), such as `10.0.0.5`.
    /// On by default. Turn it off for a panel that strangers can sign in to.
    #[env("SOKMO_PRIVATE_SERVERS", default = true)]
    pub private_servers: bool,

    /// A stand-in for the DigitalOcean API (`SOKMO_DIGITALOCEAN_API`), to work on the panel without an
    /// account. Read only when `APP_ENV` is `local` or `testing`.
    #[env("SOKMO_DIGITALOCEAN_API")]
    pub digitalocean_api: Option<String>,
}

impl Sokmo {
    /// The proxy on the panel's own machine and those of `SOKMO_TRUSTED_PROXIES`.
    pub fn trusted_proxies(&self) -> impl Iterator<Item = &str> {
        ["127.0.0.1", "::1"].into_iter().chain(listed(&self.trusted_proxies))
    }

    /// `SOKMO_PANEL_IP`, or `None` when it is unset or blank.
    pub fn panel_ip(&self) -> Option<&str> {
        self.panel_ip.as_deref().map(str::trim).filter(|ip| !ip.is_empty())
    }

    pub fn deploy_options(&self) -> DeployOptions {
        DeployOptions {
            health_timeout: self.health_timeout.into(),
            health_interval: std::time::Duration::from_millis(self.health_interval_ms),
            ..DeployOptions::default()
        }
    }
}

fn listed(text: &str) -> impl Iterator<Item = &str> {
    text.split(',').map(str::trim).filter(|part| !part.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_may_be_empty_or_have_spaces_and_a_last_comma() {
        assert_eq!(listed("").count(), 0);
        assert!(listed(" 172.17.0.1, 10.0.0.0/8 ,").eq(["172.17.0.1", "10.0.0.0/8"]));
    }
}
