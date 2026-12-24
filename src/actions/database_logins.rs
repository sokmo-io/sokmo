//! The login that an app uses for its own database.

use std::net::IpAddr;

use laravel::rate_limit::{self, Limit};
use serde::Serialize;
use serde_json::json;
use sokmo_engine::database::DatabaseKind;
use url::Url;

use super::environments;
use crate::models::{AuditLog, Site, User};
use crate::support::redact::urlencoding_decode;

/// The port on a person's own computer that the SSH tunnel opens.
pub const TUNNEL_PORT: u16 = 5433;

/// One beside the port of the program, which may run on that computer too.
pub const fn tunnel_port(kind: DatabaseKind) -> u16 {
    match kind {
        DatabaseKind::Postgresql => TUNNEL_PORT,
        DatabaseKind::Mysql | DatabaseKind::Mariadb => 3307,
    }
}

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
    if !site.uses_program() {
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
fn parse(raw: &str, managed: Option<IpAddr>, encrypted: bool) -> Option<AppLogin> {
    let mut url = Url::parse(raw).ok()?;
    let kind = match url.scheme() {
        "postgres" | "postgresql" => DatabaseKind::Postgresql,
        "mysql" => DatabaseKind::Mysql,
        _ => return None,
    };
    let decoded = |text: &str| urlencoding_decode(text).ok();
    let host = url.host_str()?.trim_matches(['[', ']']).to_owned();
    let port = url.port().unwrap_or(kind.port());
    let tunnel = managed.is_some_and(|address| {
        port == kind.port()
            && (host.parse() == Ok(address) || (address.is_loopback() && matches!(host.as_str(), "localhost" | "::1")))
    });
    if tunnel {
        url.set_host(Some("127.0.0.1")).ok()?;
        url.set_port(Some(tunnel_port(kind))).ok()?;
        // The certificate the app checks is on the server, not on this person's computer.
        let require = match kind {
            DatabaseKind::Postgresql => "sslmode=require",
            DatabaseKind::Mysql | DatabaseKind::Mariadb => "ssl-mode=REQUIRED",
        };
        url.set_query(encrypted.then_some(require));
    }
    Some(AppLogin {
        host: if tunnel { "127.0.0.1".to_owned() } else { host },
        port: if tunnel { tunnel_port(kind) } else { port },
        database: decoded(url.path().trim_start_matches('/'))?,
        user: decoded(url.username())?,
        password: decoded(url.password()?)?,
        url: url.into(),
        tunnel,
    })
}

/// The database that Sokmo made for a site, and backs up.
pub(super) struct OwnDatabase {
    pub kind: DatabaseKind,
    pub name: String,
    /// Where it answers.
    pub addresses: Vec<IpAddr>,
}

impl OwnDatabase {
    /// Whether an address leads to it. `None` when it cannot be told.
    fn is_at(&self, raw: &str, php: bool) -> Option<bool> {
        let url = Url::parse(raw).ok()?;
        let kind = match url.scheme() {
            "sqlite" => return Some(false),
            scheme => program(scheme)?,
        };
        let mut host = url
            .host_str()
            .filter(|host| !host.is_empty())
            .map(|host| host.trim_matches(['[', ']']).to_owned());
        // PHP cannot read an address without a host. The driver of the others can have it in the options.
        if php && host.is_none() {
            return None;
        }
        let mut port = url.port().unwrap_or(kind.port());
        let mut name = urlencoding_decode(url.path().trim_start_matches('/')).ok()?;
        // Laravel takes each option after the `?` for a setting of the connection. The driver of the others
        // does so for PostgreSQL.
        let options = php || kind == DatabaseKind::Postgresql;
        for (key, value) in url.query_pairs() {
            match &*key {
                "host" if options && !value.is_empty() => host = Some(value.into_owned()),
                "port" if options => port = value.parse().ok()?,
                "database" if php => name = value.into_owned(),
                "dbname" if options && !php => name = value.into_owned(),
                "socket" if !php && kind != DatabaseKind::Postgresql => return None,
                "unix_socket" if php && kind != DatabaseKind::Postgresql => return None,
                _ => {}
            }
        }
        // The path of a socket leads nowhere that Sokmo knows.
        let host = host.filter(|host| !host.contains(['%', '/']))?;
        Some(self.is(kind, &host, port, &name))
    }

    /// Whether the address in one key leads to it. `None` when it cannot be told.
    pub fn is_in(&self, environment: &str, key: &str, php: bool) -> Option<bool> {
        self.is_at(&environments::last_value(environment, key)??, php)
    }

    /// Whether an app with this environment uses it. `None` when it cannot be told.
    pub fn is_used(&self, environment: &str, php: bool) -> Option<bool> {
        if !php {
            return self.is_in(environment, "DATABASE_URL", php);
        }
        let value = |key| environments::last_value(environment, key).filter(|value| value.as_deref() != Some(""));
        // Laravel reads the parts only without an address.
        if let Some(url) = value("DB_URL") {
            return self.is_at(&url?, php);
        }
        let kind = match value("DB_CONNECTION") {
            Some(connection) => match connection?.as_str() {
                "sqlite" => return Some(false),
                connection => program(connection)?,
            },
            // The app's own files choose it, and it has a host.
            None => value("DB_HOST").map(|_| self.kind)?,
        };
        let host = value("DB_HOST").unwrap_or_else(|| Some("localhost".to_owned()))?;
        let port = value("DB_PORT").map_or(Some(kind.port()), |port| port?.parse().ok())?;
        Some(self.is(kind, &host, port, &value("DB_DATABASE")??))
    }

    fn is(&self, kind: DatabaseKind, host: &str, port: u16, name: &str) -> bool {
        let here = self.addresses.iter().any(IpAddr::is_loopback);
        let reached = match host.parse::<IpAddr>() {
            Ok(address) => self.addresses.contains(&address) || (address.is_loopback() && here),
            Err(_) => host == "localhost" && here,
        };
        reached && kind.port() == self.kind.port() && port == kind.port() && name == self.name
    }
}

/// The program behind the scheme of an address, or a connection of Laravel.
fn program(scheme: &str) -> Option<DatabaseKind> {
    match scheme {
        "postgres" | "postgresql" | "pgsql" => Some(DatabaseKind::Postgresql),
        "mysql" | "mariadb" => Some(DatabaseKind::Mysql),
        _ => None,
    }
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
    fn a_mysql_login_has_its_own_ports() {
        let raw = "mysql://shop:secret@127.0.0.1:3306/shop";
        let login = parse(raw, Some("127.0.0.1".parse().unwrap()), false).unwrap();
        assert!(login.tunnel);
        assert_eq!(login.url, "mysql://shop:secret@127.0.0.1:3307/shop");
        let raw = "mysql://shop:secret@203.0.113.9/shop?ssl-ca=/etc/ca.pem";
        let login = parse(raw, Some("203.0.113.9".parse().unwrap()), true).unwrap();
        assert_eq!(login.url, "mysql://shop:secret@127.0.0.1:3307/shop?ssl-mode=REQUIRED");
    }

    #[test]
    fn an_option_of_an_address_decides_over_its_host_port_and_name() {
        let own = OwnDatabase {
            kind: DatabaseKind::Postgresql,
            name: "shop".into(),
            addresses: vec!["127.0.0.1".parse().unwrap()],
        };
        let used = |options: &str, php| {
            let key = if php { "DB_URL" } else { "DATABASE_URL" };
            own.is_used(
                &format!("{key}=postgres://shop:secret@127.0.0.1:5432/shop?{options}"),
                php,
            )
        };
        for (options, rust, php) in [
            ("sslmode=disable", Some(true), Some(true)),
            ("dbname=orders", Some(false), Some(true)),
            ("database=orders", Some(true), Some(false)),
            ("host=db.example.com", Some(false), Some(false)),
            ("host=127.0.0.1&port=5432", Some(true), Some(true)),
            ("port=6432", Some(false), Some(false)),
            ("host=/run/postgresql", None, None),
            ("host=", Some(true), Some(true)),
            ("port=x", None, None),
        ] {
            assert_eq!((used(options, false), used(options, true)), (rust, php), "{options}");
        }
        let elsewhere = "DATABASE_URL=postgres://shop:secret@db.example.com/other?host=localhost&dbname=shop";
        assert_eq!(own.is_used(elsewhere, false), Some(true));
        // The driver takes an address without a host, and then a host from the options.
        let without = |options: &str| own.is_used(&format!("DATABASE_URL=postgres:///shop?{options}"), false);
        assert_eq!(without("host=127.0.0.1&user=shop&password=secret"), Some(true));
        assert_eq!(without("host=db.example.com"), Some(false));
        assert_eq!(without("sslmode=disable"), None);

        let own = OwnDatabase {
            kind: DatabaseKind::Mysql,
            ..own
        };
        let mysql = |options: &str| format!("mysql://shop:secret@127.0.0.1/shop?{options}");
        // The driver for MySQL knows none of them.
        let rust = format!("DATABASE_URL={}", mysql("host=db.example.com&dbname=orders"));
        assert_eq!(own.is_used(&rust, false), Some(true));
        assert_eq!(
            own.is_used(&format!("DATABASE_URL={}", mysql("socket=/run/a.sock")), false),
            None
        );
        assert_eq!(
            own.is_used(&format!("DB_URL={}", mysql("host=db.example.com")), true),
            Some(false)
        );
        assert_eq!(
            own.is_used(&format!("DB_URL={}", mysql("unix_socket=/run/a.sock")), true),
            None
        );
        // Each knows only its own word for it.
        let rust = "DATABASE_URL=mysql://shop:secret@db.example.com/orders?unix_socket=/run/a.sock";
        assert_eq!(own.is_used(rust, false), Some(false));
        let php = "DB_URL=mysql://shop:secret@db.example.com/orders?socket=/run/a.sock";
        assert_eq!(own.is_used(php, true), Some(false));
    }

    #[test]
    fn what_is_not_a_login_is_not_shown() {
        for raw in [
            "",
            "sqlite:///home/shop/shop/shared/database.sqlite",
            "postgres://shop@127.0.0.1/shop",
            "shop",
        ] {
            assert_eq!(parse(raw, None, false), None, "{raw}");
        }
    }
}
