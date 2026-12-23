//! The login that an app uses for its own database.

use laravel::rate_limit::{self, Limit};
use serde::Serialize;
use serde_json::json;
use url::Url;

use crate::models::{AuditLog, Site, User};
use crate::support::redact::urlencoding_decode;

/// The port on a person's own computer that the SSH tunnel opens.
pub const TUNNEL_PORT: u16 = 5433;

/// What somebody does with the login. The Diary says which.
#[derive(Clone, Copy, Debug, PartialEq, Eq, laravel::Enum, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginUse {
    Show,
    Copy,
}

/// Where a database app on somebody's computer connects, and as whom.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct AppLogin {
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub password: String,
    /// All of it in one address.
    pub url: String,
    /// The address is the near end of the SSH tunnel.
    pub tunnel: bool,
}

/// Reads the login from the site's environment, and writes in the Diary who asked for it.
pub async fn app_login(user: &User, site: &Site, purpose: LoginUse) -> laravel::Result<Option<AppLogin>> {
    rate_limit::attempt(&format!("database:login:{}", user.id), Limit::per_minute(10)).await??;
    let Some(login) = read(site) else {
        return Ok(None);
    };
    AuditLog::user(
        user,
        "site.database_login",
        &site.domain,
        "succeeded",
        Some(json!({"how": if purpose == LoginUse::Copy { "copied" } else { "shown" }})),
    )
    .await?;
    Ok(Some(login))
}

pub(super) fn read(site: &Site) -> Option<AppLogin> {
    if site.database == "none" {
        return None;
    }
    let raw = super::environments::contents(site)
        .lines()
        .find_map(|line| line.strip_prefix("DATABASE_URL="))?;
    parse(
        &super::environments::unquote(raw),
        super::databases::tunnel_address(site),
        site.database_network.as_deref() == Some("public"),
    )
}

/// `managed` is the address of the database that Sokmo made. Somebody may have put another one in the
/// environment, and the tunnel does not lead there.
fn parse(raw: &str, managed: Option<std::net::IpAddr>, encrypted: bool) -> Option<AppLogin> {
    let mut url = Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "postgres" | "postgresql") {
        return None;
    }
    let decoded = |text: &str| urlencoding_decode(text).ok();
    let host = url.host_str()?.trim_matches(['[', ']']).to_owned();
    let port = url.port().unwrap_or(5432);
    let tunnel = managed.is_some_and(|address| {
        port == 5432
            && (host.parse() == Ok(address) || (address.is_loopback() && matches!(host.as_str(), "localhost" | "::1")))
    });
    if tunnel {
        url.set_host(Some("127.0.0.1")).ok()?;
        url.set_port(Some(TUNNEL_PORT)).ok()?;
        // The certificate the app checks is on the server, not on this person's computer.
        url.set_query(encrypted.then_some("sslmode=require"));
    }
    Some(AppLogin {
        host: if tunnel { "127.0.0.1".to_owned() } else { host },
        port: if tunnel { TUNNEL_PORT } else { port },
        database: decoded(url.path().trim_start_matches('/'))?,
        user: decoded(url.username())?,
        password: decoded(url.password()?)?,
        url: url.into(),
        tunnel,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_managed_database_is_reached_through_the_tunnel() {
        let local = Some("127.0.0.1".parse().unwrap());
        for host in ["127.0.0.1:5432", "localhost", "[::1]:5432"] {
            let login = parse(&format!("postgres://shop:p%2Fss@{host}/shop_2"), local, false).unwrap();
            assert!(login.tunnel, "{host}");
            assert_eq!((login.host.as_str(), login.port), ("127.0.0.1", 5433));
            assert_eq!((login.user.as_str(), login.database.as_str()), ("shop", "shop_2"));
            assert_eq!(login.password, "p/ss");
            assert_eq!(login.url, "postgres://shop:p%2Fss@127.0.0.1:5433/shop_2");
        }
    }

    #[test]
    fn a_database_server_over_the_internet_keeps_the_encryption() {
        let raw = "postgres://shop:secret@203.0.113.9:5432/shop?sslmode=verify-full&sslrootcert=/etc/ca.pem";
        let login = parse(raw, Some("203.0.113.9".parse().unwrap()), true).unwrap();
        assert_eq!(login.url, "postgres://shop:secret@127.0.0.1:5433/shop?sslmode=require");
    }

    #[test]
    fn another_database_keeps_its_own_address() {
        let raw = "postgresql://shop:secret@db.example.com:6432/shop?sslmode=require";
        let login = parse(raw, Some("127.0.0.1".parse().unwrap()), false).unwrap();
        assert!(!login.tunnel);
        assert_eq!((login.host.as_str(), login.port), ("db.example.com", 6432));
        assert_eq!(login.url, raw);
    }

    #[test]
    fn what_is_not_a_postgresql_login_is_not_shown() {
        for raw in [
            "",
            "mysql://shop:secret@127.0.0.1/shop",
            "postgres://shop@127.0.0.1/shop",
            "shop",
        ] {
            assert_eq!(parse(raw, None, false), None, "{raw}");
        }
    }
}
