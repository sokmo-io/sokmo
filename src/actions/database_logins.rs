//! The login that an app uses for its own database.

use std::net::{IpAddr, Ipv4Addr};

use laravel::rate_limit::{self, Limit};
use serde::Serialize;
use serde_json::json;
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::look::DatabaseAddress;
use url::Url;

use super::databases::{SOCKET_FOLDERS, placed_database, tunnel_address};
use super::environments;
use crate::models::{AuditLog, Runtime, Server, Site, User};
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
    let Some(login) = read(site).await? else {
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

/// From the same key as [`tunnel_address`], so that both lead to one server. When none leads to the site's own
/// database, from the first one that the app reads.
pub(super) async fn read(site: &Site) -> laravel::Result<Option<AppLogin>> {
    if !site.uses_program() {
        return Ok(None);
    }
    let used = placed_database(site).await?.and_then(|own| own.used_by(site));
    // Beside the site the tunnel ends at 127.0.0.1, and that is the same database as at another address of the server.
    let end = tunnel_address(site)
        .await?
        .and(used.as_ref().map(|(address, _)| *address));
    let first = || addresses(environments::contents(site), site.runtime, site.database_program()).next();
    let Some(url) = used.map(|(_, url)| url).or_else(first) else {
        return Ok(None);
    };
    Ok(login_at(site, &url, end))
}

fn login_at(site: &Site, raw: &str, tunnel: Option<IpAddr>) -> Option<AppLogin> {
    let encrypted = site.database_network.as_deref() == Some("public");
    parse(raw, site.runtime == Runtime::Php, tunnel, encrypted)
}

/// The password in the address of the site's own database at `address`, when it has the login that Sokmo made.
pub(super) fn password_at(raw: &str, php: bool, address: IpAddr, name: &str) -> Option<String> {
    parse(raw, php, Some(address), false)
        .filter(|login| login.tunnel && login.user == name && login.database == name)
        .map(|login| login.password)
        .filter(|password| super::databases::made_here(password))
}

/// The last password of that login in the lines that the environment had before, the newest at the end.
pub(super) fn last_password(retired: &str, php: bool, address: IpAddr, name: &str) -> Option<String> {
    retired.lines().rev().find_map(|line| {
        let raw = line
            .strip_prefix("DATABASE_URL=")
            .or_else(|| line.strip_prefix("DB_URL="))?;
        password_at(&environments::unquote(raw), php, address, name)
    })
}

/// Why Sokmo cannot put a new password into the addresses of the site's own database. It replaces the old
/// one, `managed`, as text where it stands before the `@`.
pub(super) async fn not_writable(site: &Site, managed: Option<&str>) -> laravel::Result<Option<String>> {
    let php = site.runtime == Runtime::Php;
    let open = tunnel_address(site).await?.is_some();
    let own = placed_database(site).await?.filter(|_| open);
    let value = |key| environments::value_in(environments::contents(site), key, site.runtime).flatten();
    // PHP can have an address of its own in the second one.
    let second = php.then(|| value("DB_URL")).flatten();
    for (key, raw) in [("DATABASE_URL", value("DATABASE_URL")), ("DB_URL", second)] {
        let Some(url) = raw.as_deref().and_then(|raw| Url::parse(raw).ok()) else {
            continue;
        };
        let end = own.as_ref().and_then(|own| own.reached_by(url.as_str(), php));
        let login = login_at(site, url.as_str(), end);
        if login.as_ref().is_some_and(|login| !login.tunnel) {
            continue;
        }
        if Goal::of(&url, php).is_some_and(|goal| goal.user.is_some() || goal.password.is_some()) {
            return Ok(Some(format!(
                "{key} names a user or a password after the question mark. Put them before the @ on the Environment tab first."
            )));
        }
        if login.is_some_and(|login| managed == Some(login.password.as_str())) && url.password() != managed {
            return Ok(Some(format!(
                "The password in {key} is written with % signs, so Sokmo cannot replace it. Write it without them on the Environment tab first."
            )));
        }
    }
    Ok(None)
}

/// Whether the app comes over a socket that stands in its address, and not in `DB_HOST`.
pub(super) fn has_socket_address(site: &Site) -> bool {
    let environment = environments::contents(site);
    let given =
        |key| environments::value_in(environment, key, site.runtime).is_some_and(|value| value.as_deref() != Some(""));
    (given("DB_URL") || given("DATABASE_URL"))
        // The agents that this is asked for do not know the runtime.
        && DatabaseAddress::from_environment(environment, None).is_some_and(|address| address.is_socket())
}

/// `managed` is the address of the database that Sokmo made. Somebody may have put another one in the
/// environment, and the tunnel does not lead there.
fn parse(raw: &str, php: bool, managed: Option<IpAddr>, encrypted: bool) -> Option<AppLogin> {
    let mut url = Url::parse(raw).ok()?;
    match url.scheme() {
        "postgres" | "postgresql" | "mysql" => {}
        // Every app for MySQL opens MariaDB too, and few of them know this word.
        "mariadb" => url.set_scheme("mysql").ok()?,
        // Only PHP reads this one, and no database app on a person's computer does.
        "pgsql" if php => url.set_scheme("postgres").ok()?,
        _ => return None,
    }
    let Goal {
        kind,
        host,
        port,
        name,
        user,
        password,
    } = Goal::of(&url, php)?;
    let here = managed.is_some_and(|address| address.is_loopback());
    let ours = port == kind.port()
        && match &host {
            Host::Socket => here,
            Host::Network(host) => {
                host.parse().is_ok_and(|address| managed == Some(address))
                    || (here && matches!(host.as_str(), "localhost" | "::1"))
            }
        };
    let host = match host {
        _ if ours => "127.0.0.1".to_owned(),
        Host::Network(host) => host,
        // No other computer can use the socket of a server.
        Host::Socket => return None,
    };
    if ours {
        url.set_host(Some(&host)).ok()?;
        url.set_port(Some(tunnel_port(kind))).ok()?;
        if decoded(url.path().trim_start_matches('/'))? != name {
            url.set_path(&encoded(&name));
        }
        if let Some(user) = &user {
            url.set_username(&encoded(user)).ok()?;
        }
        if let Some(password) = &password {
            url.set_password(Some(&encoded(password))).ok()?;
        }
        // The certificate the app checks is on the server, not on this person's computer.
        let require = match kind {
            DatabaseKind::Postgresql => "sslmode=require",
            DatabaseKind::Mysql | DatabaseKind::Mariadb => "ssl-mode=REQUIRED",
        };
        url.set_query(encrypted.then_some(require));
    }
    // Go reads a plus in an option as it is, and Rust as a space.
    if !php && [&user, &password].into_iter().flatten().any(|text| text.contains(' ')) {
        return None;
    }
    let user = match user {
        Some(user) if user.is_empty() => return None,
        Some(user) => user,
        None => decoded(url.username())?,
    };
    let password = match password {
        Some(password) => password,
        None => decoded(url.password()?)?,
    };
    Some(AppLogin {
        host,
        port: if ours { tunnel_port(kind) } else { port },
        database: name,
        user,
        password,
        url: url.into(),
        tunnel: ours,
    })
}

fn decoded(text: &str) -> Option<String> {
    urlencoding_decode(text).ok()
}

/// For one part of an address. The setters of `Url` leave a `%` as it is.
fn encoded(text: &str) -> String {
    url::form_urlencoded::byte_serialize(text.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}

/// Where an address leads, after its options.
struct Goal {
    kind: DatabaseKind,
    host: Host,
    port: u16,
    name: String,
    /// Only when an option names them. Then they count, and not those before the `@`.
    user: Option<String>,
    password: Option<String>,
}

enum Host {
    /// A name or an IP address.
    Network(String),
    /// The socket of PostgreSQL on the app's own server.
    Socket,
}

impl Host {
    /// `None` for another socket, which leads nowhere that Sokmo knows.
    fn of(host: &str, kind: DatabaseKind) -> Option<Self> {
        if kind == DatabaseKind::Postgresql && SOCKET_FOLDERS.contains(&host.trim_end_matches('/')) {
            return Some(Self::Socket);
        }
        (!host.contains(['%', '/'])).then(|| Self::Network(host.to_owned()))
    }
}

impl Goal {
    /// `None` when it cannot be told.
    fn of(url: &Url, php: bool) -> Option<Self> {
        let kind = program(url.scheme())?;
        let mut host = match url.host_str().filter(|host| !host.is_empty()) {
            Some(host) => Some(urlencoding_decode(host.trim_matches(['[', ']'])).ok()?),
            None => None,
        };
        // PHP cannot read an address without a host. The driver of the others can have it in the options.
        if php && host.is_none() {
            return None;
        }
        let mut port = url.port().unwrap_or(kind.port());
        let mut name = urlencoding_decode(url.path().trim_start_matches('/')).ok()?;
        // Laravel takes each option after the `?` for a setting of the connection. The driver of the others
        // does so for PostgreSQL.
        let options = php || kind == DatabaseKind::Postgresql;
        let (mut user, mut password) = (None, None);
        for (key, value) in url.query_pairs() {
            match &*key {
                "host" if options && !value.is_empty() => host = Some(value.into_owned()),
                "port" if options => port = value.parse().ok()?,
                "database" if php => name = value.into_owned(),
                "dbname" if options && !php => name = value.into_owned(),
                "username" if php => user = Some(value.into_owned()),
                "user" if options && !php => user = Some(value.into_owned()),
                "password" if options => password = Some(value.into_owned()),
                "socket" if !php && kind != DatabaseKind::Postgresql => return None,
                "unix_socket" if php && kind != DatabaseKind::Postgresql => return None,
                _ => {}
            }
        }
        let host = Host::of(&host?, kind)?;
        Some(Self {
            kind,
            host,
            port,
            name,
            user,
            password,
        })
    }
}

/// Whether the options of an address leave the tables where they are. Those of PostgreSQL can choose another schema, and
/// those for PHP are settings of the connection, such as a prefix for each table.
pub(super) fn names_only_the_place(raw: &str, php: bool) -> bool {
    let Ok(url) = Url::parse(raw) else { return false };
    url.query_pairs().all(|(key, _)| {
        // `Goal::of` reads the first ones.
        let place = if php {
            ["host", "port", "database", "username", "password"]
        } else {
            ["host", "port", "dbname", "user", "password"]
        };
        place.contains(&&*key)
            || key.starts_with("ssl")
            || key.starts_with("pool_")
            || matches!(
                &*key,
                "application_name"
                    | "channel_binding"
                    | "charset"
                    | "collation"
                    | "connect_timeout"
                    | "loc"
                    | "parseTime"
                    | "statement-cache-capacity"
                    | "time-zone"
                    | "timezone"
                    | "tls"
            )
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
    pub fn on(site: &Site, host: &Server) -> Self {
        let here = site.database_server_id.is_none();
        Self {
            kind: site.database_program(),
            name: site.database_name(),
            addresses: here
                .then_some(Ipv4Addr::LOCALHOST.into())
                .into_iter()
                .chain([host.ip_address])
                .chain(host.private_ip_address)
                .collect(),
        }
    }

    /// Whether an address leads to it. `None` when it cannot be told.
    fn is_at(&self, raw: &str, php: bool) -> Option<bool> {
        let url = Url::parse(raw).ok()?;
        if url.scheme() == "sqlite" {
            return Some(false);
        }
        let goal = Goal::of(&url, php)?;
        Some(self.is(goal.kind, &goal.host, goal.port, &goal.name))
    }

    /// Whether the address in one key leads to it. `None` when it cannot be told.
    pub fn is_in(&self, environment: &str, key: &str, runtime: Runtime) -> Option<bool> {
        self.is_at(
            &environments::value_in(environment, key, runtime)??,
            runtime == Runtime::Php,
        )
    }

    /// Whether PHP uses it through `DB_HOST` and the keys beside it. Laravel reads them only without a `DB_URL`.
    pub fn is_in_parts(&self, environment: &str, php: bool) -> bool {
        let address = environments::last_value(environment, "DB_URL");
        php && address.is_none_or(|address| address.as_deref() == Some(""))
            && self.is_used(environment, Runtime::Php) == Some(true)
    }

    /// Whether an app with this environment uses it. `None` when it cannot be told.
    pub fn is_used(&self, environment: &str, runtime: Runtime) -> Option<bool> {
        if runtime != Runtime::Php {
            return self.is_in(environment, "DATABASE_URL", runtime);
        }
        let value = |key| environments::last_value(environment, key).filter(|value| value.as_deref() != Some(""));
        // Laravel reads the parts only without an address.
        if let Some(url) = value("DB_URL") {
            return self.is_at(&url?, true);
        }
        if value("DB_CONNECTION").flatten().as_deref() == Some("sqlite") {
            return Some(false);
        }
        let Parts { kind, host, port, name } = Parts::of(environment, self.kind)?;
        let host = Host::of(&host, kind);
        Some(host.is_some_and(|host| self.is(kind, &host, port, &name)))
    }

    /// The first address of the app that leads to the server of this database, and which one of the server's it is.
    /// The name does not count: a tunnel opens no database, and another one there is still on this server.
    pub fn used_by(&self, site: &Site) -> Option<(IpAddr, String)> {
        let php = site.runtime == Runtime::Php;
        addresses(environments::contents(site), site.runtime, self.kind)
            .find_map(|raw| Some((self.reached_by(&raw, php)?, raw)))
    }

    fn reached_by(&self, raw: &str, php: bool) -> Option<IpAddr> {
        let goal = Goal::of(&Url::parse(raw).ok()?, php)?;
        self.reached(goal.kind, &goal.host, goal.port)
    }

    fn is(&self, kind: DatabaseKind, host: &Host, port: u16, name: &str) -> bool {
        self.reached(kind, host, port).is_some() && name == self.name
    }

    /// Which of the addresses this is, when the program answers there.
    fn reached(&self, kind: DatabaseKind, host: &Host, port: u16) -> Option<IpAddr> {
        let here = self.addresses.iter().any(IpAddr::is_loopback);
        let address = match host {
            Host::Socket => Ipv4Addr::LOCALHOST.into(),
            Host::Network(host) if host == "localhost" => Ipv4Addr::LOCALHOST.into(),
            Host::Network(host) => host.parse::<IpAddr>().ok()?,
        };
        let known = self.addresses.contains(&address) || (address.is_loopback() && here);
        (known && kind.port() == self.kind.port() && port == kind.port()).then_some(address)
    }
}

/// The addresses in the environment, in the order in which the app looks for them.
fn addresses(environment: &str, runtime: Runtime, usual: DatabaseKind) -> impl Iterator<Item = String> {
    let url = |key| {
        let value = environments::value_in(environment, key, runtime).flatten();
        value.filter(|value| !value.is_empty())
    };
    let first =
        (runtime == Runtime::Php).then(|| url("DB_URL").or_else(|| Parts::of(environment, usual)?.url(environment)));
    // Laravel for PHP before 11 reads this one, and so do the others.
    first.flatten().into_iter().chain(url("DATABASE_URL"))
}

/// What Laravel for PHP reads from the keys beside each other when there is no `DB_URL`.
struct Parts {
    kind: DatabaseKind,
    host: String,
    port: u16,
    name: String,
}

impl Parts {
    /// `None` when it cannot be told.
    fn of(environment: &str, usual: DatabaseKind) -> Option<Self> {
        let value = |key| environments::last_value(environment, key).filter(|value| value.as_deref() != Some(""));
        if value("DB_URL").is_some() {
            return None;
        }
        let kind = match value("DB_CONNECTION") {
            Some(connection) => program(&connection?)?,
            // The app's own files choose it, and it has a host.
            None => value("DB_HOST").map(|_| usual)?,
        };
        Some(Self {
            kind,
            host: value("DB_HOST").unwrap_or_else(|| Some("localhost".to_owned()))?,
            port: value("DB_PORT").map_or(Some(kind.port()), |port| port?.parse().ok())?,
            name: value("DB_DATABASE")??,
        })
    }

    /// All of them in one address, with the login beside them.
    fn url(&self, environment: &str) -> Option<String> {
        let value = |key| environments::last_value(environment, key).flatten();
        let scheme = match self.kind {
            DatabaseKind::Postgresql => "postgres",
            DatabaseKind::Mysql | DatabaseKind::Mariadb => "mysql",
        };
        let host = match self.host.parse::<IpAddr>() {
            Ok(IpAddr::V6(address)) => format!("[{address}]"),
            // A folder with a socket.
            _ => encoded(&self.host),
        };
        let mut url = Url::parse(&format!("{scheme}://{host}:{}", self.port)).ok()?;
        url.set_path(&encoded(&self.name));
        url.set_username(&encoded(&value("DB_USERNAME").unwrap_or_default()))
            .ok()?;
        url.set_password(value("DB_PASSWORD").map(|password| encoded(&password)).as_deref())
            .ok()?;
        Some(url.into())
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
    fn the_newest_of_the_older_addresses_has_the_last_password() {
        let (first, last) = ("a".repeat(32), "b".repeat(32));
        let line = |key: &str, password: &str| format!("{key}=\"postgres://shop:{password}@10.0.0.8:5432/shop\"\n");
        let known = |retired: &str| last_password(retired, true, "10.0.0.8".parse().unwrap(), "shop");
        let other = "DATABASE_URL=postgres://shop:other@db.example.com:5432/shop\n";
        for key in ["DATABASE_URL", "DB_URL"] {
            let retired = [line("DATABASE_URL", &first), line(key, &last), other.to_owned()].concat();
            assert_eq!(known(&retired), Some(last.clone()), "{key}");
        }
        assert_eq!(known(other), None);
    }

    #[test]
    fn a_managed_database_is_reached_through_the_tunnel() {
        let local = Some("127.0.0.1".parse().unwrap());
        for host in ["127.0.0.1:5432", "localhost", "[::1]:5432"] {
            let login = parse(&format!("postgres://shop:p%2Fss@{host}/shop_2"), false, local, false).unwrap();
            assert!(login.tunnel, "{host}");
            assert_eq!((login.host.as_str(), login.port), ("127.0.0.1", 5433));
            assert_eq!((login.user.as_str(), login.database.as_str()), ("shop", "shop_2"));
            assert_eq!(login.password, "p/ss");
            assert_eq!(login.url, "postgres://shop:p%2Fss@127.0.0.1:5433/shop_2");
        }
    }

    #[test]
    fn the_socket_of_the_server_is_the_managed_database_too() {
        let local = Some("127.0.0.1".parse().unwrap());
        for address in [
            "127.0.0.1:5432/shop_2?host=/var/run/postgresql",
            "127.0.0.1/shop_2?host=/run/postgresql/&port=5432",
            "localhost/shop_2?sslmode=prefer&host=%2Fvar%2Frun%2Fpostgresql",
            "%2Fvar%2Frun%2Fpostgresql/shop_2",
        ] {
            for php in [false, true] {
                let login = parse(&format!("postgres://shop:p%2Fss@{address}"), php, local, false).unwrap();
                assert!(login.tunnel, "{address}");
                assert_eq!((login.host.as_str(), login.port), ("127.0.0.1", 5433));
                assert_eq!((login.user.as_str(), login.database.as_str()), ("shop", "shop_2"));
                assert_eq!(login.password, "p/ss");
                assert_eq!(login.url, "postgres://shop:p%2Fss@127.0.0.1:5433/shop_2");
            }
        }
        let raw = "postgres://shop:secret@127.0.0.1:5432/shop?host=/var/run/postgresql";
        // Another database, or one that Sokmo does not know: nobody can open it from outside.
        for managed in [None, Some("203.0.113.9".parse().unwrap())] {
            assert_eq!(parse(raw, false, managed, false), None);
        }
        for options in ["host=/tmp", "host=/var/run/postgresql&port=5433"] {
            let raw = format!("postgres://shop:secret@127.0.0.1:5432/shop?{options}");
            assert_eq!(parse(&raw, false, local, false), None, "{options}");
        }
    }

    #[test]
    fn the_login_leads_where_the_options_say() {
        let local = Some("127.0.0.1".parse().unwrap());
        let raw = "postgres://shop:secret@127.0.0.1:5432/shop?host=db.example.com&port=6432";
        let login = parse(raw, false, local, false).unwrap();
        assert!(!login.tunnel);
        assert_eq!((login.host.as_str(), login.port), ("db.example.com", 6432));
        assert_eq!(login.url, raw);
        let raw = "postgres://shop:secret@127.0.0.1:5432/shop?dbname=orders";
        let login = parse(raw, false, local, false).unwrap();
        assert_eq!(login.database, "orders");
        assert_eq!(login.url, "postgres://shop:secret@127.0.0.1:5433/orders");
    }

    #[test]
    fn the_login_has_the_user_and_the_password_that_the_app_uses() {
        let local = Some("127.0.0.1".parse().unwrap());
        let login = |options: &str, php| {
            let raw = format!("postgres://shop:old@127.0.0.1:5432/shop?host=/var/run/postgresql&{options}");
            parse(&raw, php, local, false).map(|login| (login.user, login.password, login.url))
        };
        let expected = |user: &str, password: &str, written: &str| {
            let url = format!("postgres://{written}@127.0.0.1:5433/shop");
            Some((user.to_owned(), password.to_owned(), url))
        };
        // Laravel for PHP calls the user another name than the drivers of Rust and Go.
        let options = "user=web&password=first&password=p%2Fss%2525";
        assert_eq!(login(options, false), expected("web", "p/ss%25", "web:p%2Fss%2525"));
        assert_eq!(login(options, true), expected("shop", "p/ss%25", "shop:p%2Fss%2525"));
        assert_eq!(login("username=web", true), expected("web", "old", "web:old"));
        assert_eq!(login("username=web", false), expected("shop", "old", "shop:old"));
        // Rust reads a space and Go a plus.
        assert_eq!(login("password=a+b", true), expected("shop", "a b", "shop:a%20b"));
        assert_eq!(login("password=a+b", false), None);
        assert_eq!(login("user=", false), None);

        let raw = "postgres://shop:old@db.example.com/shop?password=new";
        let login = parse(raw, false, local, false).unwrap();
        assert_eq!((login.password.as_str(), login.url.as_str()), ("new", raw));
        // The driver for MySQL knows no such option.
        let raw = "mysql://shop:old@127.0.0.1/shop?user=web&password=new";
        let login = parse(raw, false, local, false).unwrap();
        assert_eq!((login.user.as_str(), login.password.as_str()), ("shop", "old"));
    }

    #[test]
    fn the_name_of_the_database_survives_the_way_into_the_new_address() {
        let local = Some("127.0.0.1".parse().unwrap());
        for (place, name, written) in [
            ("orders%2520archive", "orders%20archive", "orders%2520archive"),
            ("shop?dbname=orders%2520a%2Fb", "orders%20a/b", "orders%2520a%2Fb"),
            ("shop?dbname=shop", "shop", "shop"),
        ] {
            let raw = format!("postgres://shop:secret@127.0.0.1:5432/{place}");
            let login = parse(&raw, false, local, false).unwrap();
            assert_eq!(login.database, name, "{place}");
            assert_eq!(login.url, format!("postgres://shop:secret@127.0.0.1:5433/{written}"));
        }
    }

    #[test]
    fn a_database_on_another_server_is_not_behind_the_socket() {
        let own = |address: &str| OwnDatabase {
            kind: DatabaseKind::Postgresql,
            name: "shop".into(),
            addresses: vec![address.parse().unwrap()],
        };
        let rust = "DATABASE_URL=postgres://shop:secret@127.0.0.1:5432/shop?host=/var/run/postgresql";
        let parts = "DB_CONNECTION=pgsql\nDB_HOST=/var/run/postgresql\nDB_DATABASE=shop";
        let follows = format!("{rust}\nDB_URL=\"${{DATABASE_URL}}\"");
        for (environment, runtime) in [(rust, Runtime::Rust), (parts, Runtime::Php), (&follows, Runtime::Php)] {
            assert_eq!(
                own("127.0.0.1").is_used(environment, runtime),
                Some(true),
                "{environment}"
            );
            assert_eq!(
                own("203.0.113.9").is_used(environment, runtime),
                Some(false),
                "{environment}"
            );
        }
        let both = format!("{rust}\nDATABASE_URL=postgres://shop@db.example.com/shop");
        assert_eq!(own("127.0.0.1").is_used(&both, Runtime::Rust), Some(true));
        assert_eq!(own("127.0.0.1").is_used(&both, Runtime::Go), Some(false));
        let elsewhere = parts.replace("/var/run/postgresql", "/tmp");
        assert_eq!(own("127.0.0.1").is_used(&elsewhere, Runtime::Php), Some(false));
    }

    #[test]
    fn a_database_server_over_the_internet_keeps_the_encryption() {
        let raw = "postgres://shop:secret@203.0.113.9:5432/shop?sslmode=verify-full&sslrootcert=/etc/ca.pem";
        let login = parse(raw, false, Some("203.0.113.9".parse().unwrap()), true).unwrap();
        assert_eq!(login.url, "postgres://shop:secret@127.0.0.1:5433/shop?sslmode=require");
    }

    #[test]
    fn another_database_keeps_its_own_address() {
        let raw = "postgresql://shop:secret@db.example.com:6432/shop?sslmode=require";
        let login = parse(raw, false, Some("127.0.0.1".parse().unwrap()), false).unwrap();
        assert!(!login.tunnel);
        assert_eq!((login.host.as_str(), login.port), ("db.example.com", 6432));
        assert_eq!(login.url, raw);
    }

    #[test]
    fn a_mysql_login_has_its_own_ports() {
        let raw = "mysql://shop:secret@127.0.0.1:3306/shop";
        let login = parse(raw, false, Some("127.0.0.1".parse().unwrap()), false).unwrap();
        assert!(login.tunnel);
        assert_eq!(login.url, "mysql://shop:secret@127.0.0.1:3307/shop");
        let raw = "mysql://shop:secret@203.0.113.9/shop?ssl-ca=/etc/ca.pem";
        let login = parse(raw, false, Some("203.0.113.9".parse().unwrap()), true).unwrap();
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
                if php { Runtime::Php } else { Runtime::Rust },
            )
        };
        for (options, rust, php) in [
            ("sslmode=disable", Some(true), Some(true)),
            ("dbname=orders", Some(false), Some(true)),
            ("database=orders", Some(true), Some(false)),
            ("host=db.example.com", Some(false), Some(false)),
            ("host=127.0.0.1&port=5432", Some(true), Some(true)),
            ("port=6432", Some(false), Some(false)),
            ("port=6432&port=5432", Some(true), Some(true)),
            ("port=5432&port=6432", Some(false), Some(false)),
            (
                "host=/tmp&host=db.example.com&host=127.0.0.1&host=",
                Some(true),
                Some(true),
            ),
            ("host=/var/run/postgresql", Some(true), Some(true)),
            ("host=/run/postgresql/", Some(true), Some(true)),
            ("host=%2Fvar%2Frun%2Fpostgresql&sslmode=disable", Some(true), Some(true)),
            ("host=/var/run/postgresql&port=5433", Some(false), Some(false)),
            ("host=/tmp", None, None),
            ("host=", Some(true), Some(true)),
            ("port=x", None, None),
        ] {
            assert_eq!((used(options, false), used(options, true)), (rust, php), "{options}");
        }
        let elsewhere = "DATABASE_URL=postgres://shop:secret@db.example.com/other?host=localhost&dbname=shop";
        assert_eq!(own.is_used(elsewhere, Runtime::Rust), Some(true));
        // The driver takes an address without a host, and then a host from the options.
        let without = |options: &str| own.is_used(&format!("DATABASE_URL=postgres:///shop?{options}"), Runtime::Rust);
        assert_eq!(without("host=127.0.0.1&user=shop&password=secret"), Some(true));
        assert_eq!(without("host=db.example.com"), Some(false));
        assert_eq!(without("host=/var/run/postgresql"), Some(true));
        assert_eq!(without("sslmode=disable"), None);

        let own = OwnDatabase {
            kind: DatabaseKind::Mysql,
            ..own
        };
        let mysql = |options: &str| format!("mysql://shop:secret@127.0.0.1/shop?{options}");
        // The driver for MySQL knows none of them.
        let rust = format!("DATABASE_URL={}", mysql("host=db.example.com&dbname=orders"));
        assert_eq!(own.is_used(&rust, Runtime::Rust), Some(true));
        assert_eq!(
            own.is_used(&format!("DATABASE_URL={}", mysql("socket=/run/a.sock")), Runtime::Rust),
            None
        );
        assert_eq!(
            own.is_used(&format!("DB_URL={}", mysql("host=db.example.com")), Runtime::Php),
            Some(false)
        );
        assert_eq!(
            own.is_used(&format!("DB_URL={}", mysql("unix_socket=/run/a.sock")), Runtime::Php),
            None
        );
        // Each knows only its own word for it.
        let rust = "DATABASE_URL=mysql://shop:secret@db.example.com/orders?unix_socket=/run/a.sock";
        assert_eq!(own.is_used(rust, Runtime::Rust), Some(false));
        let php = "DB_URL=mysql://shop:secret@db.example.com/orders?socket=/run/a.sock";
        assert_eq!(own.is_used(php, Runtime::Php), Some(false));
    }

    #[test]
    fn what_is_not_a_login_is_not_shown() {
        for raw in [
            "",
            "sqlite:///home/shop/shop/shared/database.sqlite",
            "postgres://shop@127.0.0.1/shop",
            "shop",
        ] {
            assert_eq!(parse(raw, false, None, false), None, "{raw}");
        }
    }
}
