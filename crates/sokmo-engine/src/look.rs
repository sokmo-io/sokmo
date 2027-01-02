//! What a server says about a site that is down: which part of the way from a visitor to the database
//! works. Each part can be unknown on its own, and no part names a cause.

use serde::{Deserialize, Serialize};

use crate::database::DatabaseKind;
use crate::{Runtime, known};

/// The answer of `site look`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteLook {
    /// The server's own web server, such as Nginx.
    #[serde(default, deserialize_with = "known::one")]
    pub web_server: Option<UnitLook>,
    /// The unit that runs the app.
    #[serde(default, deserialize_with = "known::one")]
    pub app: Option<UnitLook>,
    /// The HTTP status that the app gives on its own socket or port, without the web server. `0` when it
    /// gives none in time.
    pub answer: Option<u16>,
    /// PostgreSQL on this server. `None` for a site that has its data here in another program.
    pub postgres: Option<PostgresLook>,
    /// That other program on this server.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "known::one")]
    pub database: Option<DatabaseLook>,
    /// What the database says to the app's own login. `None` when the app names no database that this
    /// agent knows.
    pub login: Option<LoginLook>,
    /// Whether the app's log could be read.
    pub log_read: bool,
    /// The newest error in it.
    pub error: Option<ErrorLook>,
    /// Without an error: there was more to search than the agent reads, so an older one can be there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub log_cut: bool,
}

/// What systemd says about a unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitLook {
    /// How it is now.
    pub state: UnitState,
    /// Since when, in Unix seconds.
    pub since: Option<i64>,
}

/// How a unit is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitState {
    /// It runs.
    Running,
    /// systemd starts it now, or waits to start it again after it stopped by itself.
    Restarting,
    /// It stopped by itself and does not start again.
    Failed,
    /// It does not run.
    Stopped,
}

impl UnitState {
    /// From systemd's `ActiveState`.
    pub fn from_active_state(state: &str) -> Option<Self> {
        Some(match state {
            "active" | "reloading" | "refreshing" => Self::Running,
            "activating" => Self::Restarting,
            "failed" => Self::Failed,
            "inactive" | "deactivating" | "maintenance" => Self::Stopped,
            _ => return None,
        })
    }
}

/// PostgreSQL on the site's own server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostgresLook {
    /// Its major version.
    pub version: u32,
    /// Whether it runs.
    pub runs: bool,
    /// Connections in use, and how many there can be.
    pub connections: Option<(u32, u32)>,
}

/// MySQL on the site's own server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatabaseLook {
    /// Which program.
    pub kind: DatabaseKind,
    /// Such as `9.7`.
    pub version: String,
    /// Whether it runs.
    pub runs: bool,
    /// Connections in use, and how many there can be.
    pub connections: Option<(u32, u32)>,
}

/// What the database said to the login in the site's environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginLook {
    /// It let the app in.
    Ok,
    /// The login itself. Every program says the same for one that does not exist.
    RefusedPassword,
    /// The database or its login is not there.
    DoesNotExist,
    /// Nothing answered at that address.
    NotReachable,
    /// Every connection is in use.
    TooManyConnections,
    /// It could not be tried, or the answer was another one. Also a word from a newer agent.
    #[serde(other)]
    Unknown,
}

impl LoginLook {
    /// Reads what `psql` printed. The text itself has names and addresses, so it goes no further.
    pub fn from_psql(output: &str) -> Self {
        let says = |parts: &[&str]| parts.iter().any(|part| output.contains(part));
        if output.trim() == "1" {
            Self::Ok
        } else if says(&[
            "password authentication failed",
            "no password supplied",
            // Over the socket the Linux user counts, and not the password.
            "Peer authentication failed",
        ]) {
            Self::RefusedPassword
        } else if says(&[
            "too many connections",
            "too many clients",
            "remaining connection slots are reserved",
        ]) {
            Self::TooManyConnections
        } else if says(&["\" does not exist"]) {
            Self::DoesNotExist
        } else if says(&[
            "Connection refused",
            "Connection timed out",
            "timeout expired",
            "No route to host",
            "Network is unreachable",
            "could not translate host name",
            "Name or service not known",
            "Temporary failure in name resolution",
            "No such file or directory",
        ]) {
            Self::NotReachable
        } else {
            Self::Unknown
        }
    }

    /// Reads what `mysql` or `mariadb` printed.
    pub fn from_mysql(output: &str) -> Self {
        // `ERROR 1045 (28000): Access denied for user 'shop'@'127.0.0.1' (using password: YES)`
        let number = output.lines().find_map(|line| {
            // `ERROR 2002 (HY000): Received error packet before completion of TLS handshake. The authenticity of
            // the following error cannot be verified: 1040 - Too many connections`, from `mariadb`
            let said = line.strip_prefix("ERROR ")?;
            let said = said.split_once("cannot be verified: ").map_or(said, |(_, said)| said);
            let (number, _) = said.split_once([' ', ':'])?;
            number.parse::<u16>().ok()
        });
        match number {
            None if output.lines().any(|line| line.trim() == "1") => Self::Ok,
            Some(1045 | 1698) => Self::RefusedPassword,
            // No such database, no right to it, and no login for the address of this server.
            Some(1044 | 1049 | 1130) => Self::DoesNotExist,
            Some(1040 | 1203 | 1226) => Self::TooManyConnections,
            Some(2002 | 2003 | 2005 | 2013) => Self::NotReachable,
            // Without the client it only tries the address, as with PostgreSQL.
            None => Self::from_psql(output),
            Some(_) => Self::Unknown,
        }
    }
}

/// An error that the app wrote down.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorLook {
    /// Its first line, as the app wrote it. It can hold a secret, so whoever shows it filters it first.
    pub line: String,
    /// How many equal ones there are since the asked time.
    pub count: u32,
    /// There were more errors than were read, so the count and the first time are too low.
    pub more: bool,
    /// The first and the last of them, in Unix seconds.
    pub first: i64,
    /// See `first`.
    pub last: i64,
}

/// How the app signs in to its database. It has no `Debug`, so that no log can print the password.
#[derive(Default, PartialEq, Eq)]
pub struct DatabaseAddress {
    kind: DatabaseKind,
    host: String,
    port: String,
    database: String,
    user: String,
    password: String,
    ssl_mode: String,
    root_certificate: String,
}

impl DatabaseAddress {
    /// From the site's `.env`. Laravel for Rust takes its connection only from `DATABASE_URL`.
    pub fn from_environment(environment: &str, runtime: Option<Runtime>) -> Option<Self> {
        let get = |key| {
            if runtime == Some(Runtime::Rust) && key != "DATABASE_URL" {
                return None;
            }
            value(environment, key, runtime).filter(|v| !v.is_empty())
        };
        let url = get("DB_URL").or_else(|| get("DATABASE_URL"));
        let mut address = match url {
            Some(url) => Self::from_url(&url)?,
            None => {
                let connection = get("DB_CONNECTION")?;
                let kind = DatabaseKind::ALL
                    .into_iter()
                    .find(|kind| kind.connection() == connection)?;
                Self {
                    kind,
                    host: get("DB_HOST").unwrap_or_else(|| "127.0.0.1".into()),
                    port: get("DB_PORT").unwrap_or_else(|| kind.port().to_string()),
                    database: get("DB_DATABASE")?,
                    user: get("DB_USERNAME")?,
                    password: get("DB_PASSWORD").unwrap_or_default(),
                    ssl_mode: get("DB_SSLMODE").unwrap_or_default(),
                    root_certificate: String::new(),
                }
            }
        };
        if address.kind != DatabaseKind::Postgresql {
            if address.root_certificate.is_empty() {
                address.root_certificate = get("MYSQL_ATTR_SSL_CA").unwrap_or_default();
            }
            address.ssl_mode = mysql_ssl_mode(&address.ssl_mode, !address.root_certificate.is_empty()).into();
        }
        // Each goes to the client on a line of its own.
        let safe = address.fields().iter().all(|text| !text.contains(['\n', '\r', '\0']));
        safe.then_some(address)
    }

    /// By hand: a crate for every kind of URL would make the agent a tenth larger.
    fn from_url(url: &str) -> Option<Self> {
        let (scheme, rest) = url.split_once("://")?;
        let kind = match scheme {
            "postgres" | "postgresql" | "pgsql" => DatabaseKind::Postgresql,
            "mysql" => DatabaseKind::Mysql,
            "mariadb" => DatabaseKind::Mariadb,
            _ => return None,
        };
        let (rest, options) = rest.split_once('?').unwrap_or((rest, ""));
        let (login, place) = rest.rsplit_once('@')?;
        let (user, password) = login.split_once(':').unwrap_or((login, ""));
        let (address, database) = place.split_once('/')?;
        let usual = kind.port().to_string();
        let (host, port) = match address.rsplit_once(':') {
            // The colons of an IPv6 address stand in brackets.
            Some((host, port)) if !port.contains(']') => (host, port),
            _ => (address, usual.as_str()),
        };
        let (mode, authority) = match kind {
            DatabaseKind::Postgresql => ("sslmode", "sslrootcert"),
            DatabaseKind::Mysql | DatabaseKind::Mariadb => ("ssl-mode", "ssl-ca"),
        };
        // The last of several counts, as in the drivers.
        let option = |name: &str| {
            let mut given = options.split('&').rev().filter_map(|option| option.split_once('='));
            let found = given.find(|(key, value)| *key == name && !value.is_empty());
            decoded(found.map_or("", |(_, value)| value))
        };
        let (mut host, mut port) = (decoded(host.trim_matches(['[', ']']))?, port.to_owned());
        if kind == DatabaseKind::Postgresql {
            // Laravel for PHP, Rust and Go all let these two decide, and a socket comes this way.
            host = Some(option("host")?).filter(|given| !given.is_empty()).unwrap_or(host);
            port = Some(option("port")?).filter(|given| !given.is_empty()).unwrap_or(port);
        }
        Some(Self {
            kind,
            host,
            port,
            database: decoded(database)?,
            user: decoded(user)?,
            password: decoded(password)?,
            ssl_mode: option(mode)?,
            root_certificate: option(authority)?,
        })
    }

    /// Whether the program runs on the app's own server.
    pub fn is_local(&self) -> bool {
        matches!(self.host.as_str(), "127.0.0.1" | "localhost" | "::1") || self.is_socket()
    }

    /// Whether the app comes over a socket of PostgreSQL.
    pub fn is_socket(&self) -> bool {
        self.host.starts_with('/')
    }

    /// The program that the app talks to.
    pub fn kind(&self) -> DatabaseKind {
        self.kind
    }

    /// The script that takes [`Self::input`].
    pub fn script(&self) -> &'static str {
        match self.kind {
            DatabaseKind::Postgresql => TRY_LOGIN,
            DatabaseKind::Mysql | DatabaseKind::Mariadb => TRY_MYSQL_LOGIN,
        }
    }

    /// Reads what [`Self::script`] printed. The text itself has names and addresses, so it goes no further.
    pub fn read(&self, output: &str) -> LoginLook {
        match self.kind {
            DatabaseKind::Postgresql => LoginLook::from_psql(output),
            DatabaseKind::Mysql | DatabaseKind::Mariadb => LoginLook::from_mysql(output),
        }
    }

    fn fields(&self) -> [&str; 7] {
        [
            &self.host,
            &self.port,
            &self.database,
            &self.user,
            &self.password,
            &self.ssl_mode,
            &self.root_certificate,
        ]
    }

    /// The standard input of [`Self::script`].
    pub fn input(&self) -> Vec<u8> {
        let mut input = self.fields().join("\n");
        input.push('\n');
        input.into_bytes()
    }
}

/// Signs in as the app would and asks for `1`. The values come on standard input, so that no list of
/// processes shows them. A server without a database has no client: there it only tries the address.
pub const TRY_LOGIN: &str = r#"for name in PGHOST PGPORT PGDATABASE PGUSER PGPASSWORD PGSSLMODE PGSSLROOTCERT; do
    IFS= read -r value || exit 0
    if [ -n "$value" ]; then export "$name=$value"; fi
done
export LC_ALL=C PGCONNECT_TIMEOUT=2 PGPASSFILE=/dev/null
exec </dev/null 2>&1
if [ -x /usr/bin/psql ]; then
    exec /usr/bin/timeout 3 /usr/bin/psql -XAtqw -c 'SELECT 1'
fi
/usr/bin/timeout 2 /usr/bin/bash -c ': 3<>"/dev/tcp/$PGHOST/$PGPORT"'
if [ $? = 124 ]; then echo 'Connection timed out'; fi
"#;

/// The same for MySQL and MariaDB. The password is in the environment of the client, which only the site's user can
/// read. `--get-server-public-key` is what PHP does by itself on a connection without TLS. The client of
/// MariaDB has other words, and without `--skip-ssl` it asks for TLS where the app does not.
pub const TRY_MYSQL_LOGIN: &str = r#"for name in host port database user password mode authority; do
    IFS= read -r value || exit 0
    export "$name=$value"
done
export LC_ALL=C MYSQL_PWD="$password"
exec </dev/null 2>&1
if [ -x /usr/bin/mariadb ]; then
    set -- --no-defaults --protocol=tcp --connect-timeout=2 --batch --skip-column-names \
        "--host=$host" "--port=$port" "--user=$user" "--database=$database"
    case "$mode" in
        '' | DISABLED) set -- "$@" --skip-ssl ;;
        REQUIRED) set -- "$@" --ssl --skip-ssl-verify-server-cert ;;
        *) set -- "$@" --ssl --ssl-verify-server-cert ;;
    esac
    if [ -n "$authority" ]; then set -- "$@" "--ssl-ca=$authority"; fi
    exec /usr/bin/timeout 3 /usr/bin/mariadb "$@" --execute='SELECT 1'
fi
if [ -x /usr/bin/mysql ]; then
    set -- --no-defaults --protocol=tcp --connect-timeout=2 --get-server-public-key --batch --skip-column-names \
        "--host=$host" "--port=$port" "--user=$user" "--database=$database"
    if [ -n "$mode" ]; then set -- "$@" "--ssl-mode=$mode"; fi
    if [ -n "$authority" ]; then set -- "$@" "--ssl-ca=$authority"; fi
    exec /usr/bin/timeout 3 /usr/bin/mysql "$@" --execute='SELECT 1'
fi
/usr/bin/timeout 2 /usr/bin/bash -c ': 3<>"/dev/tcp/$host/$port"'
if [ $? = 124 ]; then echo 'Connection timed out'; fi
"#;

/// The client's own word for a mode in any of its spellings.
fn mysql_ssl_mode(mode: &str, authority: bool) -> &'static str {
    match mode.to_ascii_lowercase().replace('-', "_").as_str() {
        "disabled" | "disable" => "DISABLED",
        "required" | "require" => "REQUIRED",
        "verify_ca" => "VERIFY_CA",
        "verify_identity" | "verify_full" => "VERIFY_IDENTITY",
        // An app that knows the authority checks it.
        _ if authority => "VERIFY_IDENTITY",
        _ => "",
    }
}

fn decoded(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        if byte == b'%' {
            let pair = [rest.next()?, rest.next()?];
            bytes.push(u8::from_str_radix(std::str::from_utf8(&pair).ok()?, 16).ok()?);
        } else {
            bytes.push(byte);
        }
    }
    String::from_utf8(bytes).ok()
}

/// Laravel for Rust keeps the first assignment. PHP and Go replace earlier assignments in the file.
pub fn effective<T>(runtime: Runtime, mut values: impl DoubleEndedIterator<Item = T>) -> Option<T> {
    match runtime {
        Runtime::Rust => values.next(),
        Runtime::Go | Runtime::Php => values.next_back(),
    }
}

/// The value of a key in a `.env`, with `${OTHER}` filled in as Laravel does.
/// Rust reads escapes outside quotes too. In `pa\ #word` both the space and the `#` belong to the value.
/// Older records without a runtime keep the last assignment.
pub(crate) fn value(environment: &str, key: &str, runtime: Option<Runtime>) -> Option<String> {
    let mut values = assignments(environment, key);
    let (at, raw) = match runtime {
        Some(Runtime::Rust) => values.next(),
        _ => values.last(),
    }?;
    expand(environment, at, raw, runtime, 0)
}

fn assignments<'a>(environment: &'a str, key: &str) -> impl Iterator<Item = (usize, &'a str)> {
    let lines = environment.split_inclusive('\n');
    lines.enumerate().filter_map(move |(at, line)| {
        let line = line.trim_start();
        let line = match line.strip_prefix("export") {
            Some(rest) if rest.starts_with([' ', '\t']) => rest.trim_start(),
            _ => line,
        };
        let (name, value) = line.split_once('=')?;
        (name.trim_end() == key).then_some((at, value))
    })
}

// dotenvy scans for comments before trimming. A final backslash needs the line ending to escape.
fn rust_line(raw: &str) -> Option<&str> {
    let mut letters = raw.char_indices();
    let mut quote = None;
    let mut space = false;
    while let Some((at, letter)) = letters.next() {
        match letter {
            '#' if space => return Some(raw[..at].trim()),
            '\\' => {
                letters.next()?;
            }
            '"' | '\'' if quote.is_none() => quote = Some(letter),
            _ if quote == Some(letter) => quote = None,
            _ => {}
        }
        // In dotenvy's WhiteSpace state even a second space returns to Complete.
        space = !space && quote.is_none() && letter.is_whitespace() && !matches!(letter, '\r' | '\n');
    }
    (quote.is_none() && !space).then(|| raw.trim())
}

fn before_comment(raw: &str, runtime: Option<Runtime>) -> &str {
    let mut hashes = raw.match_indices('#').map(|(at, _)| &raw[..at]);
    let before = match runtime {
        Some(Runtime::Php) => hashes.next(),
        // Go looks back from the end of the line.
        Some(Runtime::Go) => hashes.rfind(|s| s.ends_with([' ', '\t', '\x0b', '\x0c', '\r', '\u{85}', '\u{a0}'])),
        _ => hashes.find(|s| s.ends_with([' ', '\t'])),
    };
    match runtime {
        // PHP keeps a space that is not ASCII, such as one copied from a web page.
        Some(Runtime::Php) => before.map_or(raw, |s| s.trim_end_matches(|c: char| c.is_ascii_whitespace())),
        _ => before.map_or(raw, str::trim_end),
    }
}

fn value_part(raw: &str, runtime: Option<Runtime>) -> &str {
    if !raw.contains('#') {
        return raw;
    }
    let Some(quote @ ('"' | '\'')) = raw.chars().next() else {
        return before_comment(raw, runtime);
    };
    let mut escaped = false;
    for (at, letter) in raw.char_indices().skip(1) {
        if letter == quote && !escaped {
            let (quoted, after) = raw.split_at(at + 1);
            if after.trim_start().starts_with('#') {
                return quoted;
            }
            break;
        }
        escaped = letter == '\\' && (runtime == Some(Runtime::Go) || (quote == '"' && !escaped));
    }
    raw
}

fn expand(environment: &str, at: usize, raw: &str, runtime: Option<Runtime>, depth: u8) -> Option<String> {
    let lookup = |name: &str, braced: bool| {
        if depth >= 3 || (!braced && name.is_empty()) {
            return None;
        }
        // Every loader fills in what stands above, and the newest of two lines.
        let above = environment.split_inclusive('\n').take(at).collect::<String>();
        let named = |file: &str| {
            let (line, raw) = assignments(file, name).last()?;
            expand(file, line, raw, runtime, depth + 1)
        };
        match named(&above) {
            None if braced => named(environment),
            found => found,
        }
    };
    if runtime == Some(Runtime::Rust) {
        return expand_rust(rust_line(raw)?, lookup);
    }
    let raw = value_part(raw.trim(), runtime);
    if let Some(plain) = raw.strip_prefix('\'').and_then(|raw| raw.strip_suffix('\'')) {
        return Some(plain.to_owned());
    }
    let quoted = raw.strip_prefix('"').and_then(|raw| raw.strip_suffix('"'));
    let mut text = String::new();
    let mut rest = quoted.unwrap_or(raw);
    while let Some(letter) = rest.chars().next() {
        let after = &rest[letter.len_utf8()..];
        let escaped_dollar = after.starts_with('$') && runtime == Some(Runtime::Go);
        if letter == '\\' && (quoted.is_some() || escaped_dollar) {
            let next = after.chars().next()?;
            match next {
                'n' => text.push('\n'),
                '"' | '\\' | '$' => text.push(next),
                _ => text.extend(['\\', next]),
            }
            rest = &after[next.len_utf8()..];
        } else if letter == '$'
            && let Some((name, end)) = reference(after, runtime)
        {
            match lookup(name, after.starts_with('{')) {
                Some(value) => text += &value,
                // PHP leaves a name that it does not find as it stands. The others read nothing.
                None if runtime == Some(Runtime::Php) => text.extend(["${", name, "}"]),
                None => {}
            }
            rest = end;
        } else {
            text.push(letter);
            rest = after;
        }
    }
    Some(text)
}

fn expand_rust(raw: &str, lookup: impl Fn(&str, bool) -> Option<String>) -> Option<String> {
    let mut text = String::new();
    if raw.starts_with('#') {
        return Some(text);
    }
    let mut quote = None;
    let mut letters = raw.chars();
    while let Some(letter) = letters.next() {
        match letter {
            _ if quote == Some(letter) => quote = None,
            _ if quote == Some('\'') => text.push(letter),
            '"' | '\'' if quote.is_none() => quote = Some(letter),
            '\\' => match letters.next() {
                Some(c @ ('\\' | '\'' | '"' | '$' | ' ')) => text.push(c),
                Some('n') => text.push('\n'),
                Some(_) => return None,
                None => break,
            },
            ' ' | '\t' if quote.is_none() => {
                if !letters.as_str().trim_start_matches([' ', '\t']).starts_with('#') {
                    return None;
                }
                break;
            }
            '$' => {
                let rest = letters.as_str();
                let (name, end) = reference(rest, Some(Runtime::Rust))?;
                let braced = rest.starts_with('{');
                if let Some(value) = lookup(name, braced) {
                    text += &value;
                }
                letters = end.chars();
                // dotenvy consumes the separator after a bare name literally, even a backslash.
                if !braced && !end.starts_with('$') {
                    text.extend(letters.next());
                }
            }
            _ => text.push(letter),
        }
    }
    quote.is_none().then_some(text)
}

fn reference(after: &str, runtime: Option<Runtime>) -> Option<(&str, &str)> {
    if let Some(inner) = after.strip_prefix('{') {
        return inner.split_once('}');
    }
    let end = match runtime {
        Some(Runtime::Rust) => after.find(|c: char| !c.is_alphanumeric()),
        Some(Runtime::Go) => after.find(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')),
        _ => return None,
    };
    let (name, rest) = after.split_at(end.unwrap_or(after.len()));
    (runtime == Some(Runtime::Rust) || !name.is_empty()).then_some((name, rest))
}

/// What an app's log line says when it is an error, without its time and level. The shapes are those of
/// Laravel, PHP itself, Rust's `tracing`, Go's `slog` and their JSON forms.
pub fn error_in(line: &str) -> Option<String> {
    let line = without_colours(line);
    let line = line.trim();
    if line.starts_with('{') {
        return json_error(line);
    }
    for start in ["PHP Fatal error: ", "PHP Parse error: ", "panic: ", "fatal error: "] {
        if let Some(at) = line.find(start).filter(|at| *at < 80) {
            return Some(line[at..].to_owned());
        }
    }
    if line.contains(" panicked at ") {
        return Some(line.to_owned());
    }
    if line.contains("level=ERROR ") {
        let said = line.split_once("msg=").map_or(line, |(_, said)| said);
        return Some(match said.strip_prefix('"').and_then(|said| said.split_once('"')) {
            Some((said, _)) => said.to_owned(),
            None => said.to_owned(),
        });
    }
    let (before, said) = ["ERROR", "CRITICAL", "ALERT", "EMERGENCY", "FATAL"]
        .iter()
        .filter_map(|level| {
            let at = line.find(level)?;
            Some((&line[..at], &line[at + level.len()..]))
        })
        .min_by_key(|(before, _)| before.len())?;
    // Only a time stands before the level, and for Laravel the name of the environment.
    let laravel = before.starts_with('[') && before.ends_with('.') && before.len() <= 64;
    let time = before
        .split_whitespace()
        .all(|word| word.starts_with(|sign: char| sign.is_ascii_digit() || sign == '['));
    if !(laravel || time) || !said.starts_with([':', ' ', ']']) {
        return None;
    }
    let said = said.trim_start_matches([':', ' ', ']']);
    // Laravel puts the whole exception behind the message, as JSON.
    let said = said.split_once(" {\"").map_or(said, |(said, _)| said).trim();
    (!said.is_empty()).then(|| said.to_owned())
}

fn json_error(line: &str) -> Option<String> {
    let entry: serde_json::Value = serde_json::from_str(line).ok()?;
    let level = ["level_name", "level", "severity"]
        .iter()
        .find_map(|key| entry.get(key)?.as_str())?
        .to_ascii_lowercase();
    if !["error", "critical", "alert", "emergency", "fatal", "panic"].contains(&level.as_str()) {
        return None;
    }
    let said = [
        entry.get("message"),
        entry.get("msg"),
        entry.pointer("/fields/message"),
        entry.get("error"),
    ]
    .into_iter()
    .flatten()
    .find_map(|said| said.as_str())?;
    let first = said.lines().next()?.trim();
    (!first.is_empty()).then(|| first.to_owned())
}

fn without_colours(line: &str) -> String {
    let mut text = String::with_capacity(line.len());
    let mut letters = line.chars();
    while let Some(letter) = letters.next() {
        if letter == '\u{1b}' {
            for part in letters.by_ref() {
                if part.is_ascii_alphabetic() {
                    break;
                }
            }
        } else if !letter.is_control() {
            text.push(letter);
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(environment: &str) -> Option<String> {
        let address = DatabaseAddress::from_environment(environment, Some(Runtime::Php))?;
        Some(String::from_utf8(address.input()).unwrap())
    }

    #[test]
    fn rust_uses_only_database_url_for_the_database_address() {
        let file = "DATABASE_URL=postgres://shop@localhost/one\nDB_URL=postgres://shop@localhost/two\n";
        let rust = |file: &str| DatabaseAddress::from_environment(file, Some(Runtime::Rust));
        assert_eq!(rust(file).unwrap().database, "one");
        assert!(rust("DB_URL=postgres://shop@localhost/two").is_none());
        assert!(rust("DB_CONNECTION=pgsql\nDB_DATABASE=shop\nDB_USERNAME=shop").is_none());
    }

    #[test]
    fn duplicate_keys_in_a_database_address_follow_the_app() {
        let file = "DATABASE_URL=postgres://shop@localhost/one\nDATABASE_URL=postgres://shop@localhost/two\n";
        let above = "DB=one\nDB=two\nDATABASE_URL=postgres://shop@localhost/${DB}\nDB=three\n";
        for (file, runtime, name) in [
            (file, Runtime::Rust, "one"),
            (file, Runtime::Php, "two"),
            (file, Runtime::Go, "two"),
            (above, Runtime::Rust, "two"),
            (above, Runtime::Php, "two"),
            (above, Runtime::Go, "two"),
        ] {
            let address = DatabaseAddress::from_environment(file, Some(runtime)).unwrap();
            assert!(address.database == name, "DATABASE_URL");
        }
    }

    #[test]
    fn comments_in_env_follow_the_site_runtime() {
        let runtimes = [Some(Runtime::Php), Some(Runtime::Go), Some(Runtime::Rust), None];
        for (line, expected) in [
            ("X=false # local", ["false"; 4]),
            ("X=one\t# note", ["one"; 4]),
            ("X='one # two' # note", ["one # two"; 4]),
            ("X=\"one # two\" # note", ["one # two"; 4]),
            ("X=\"a\\\" # b\" # note", ["a\" # b"; 4]),
            ("X=one#two", ["one", "one#two", "one#two", "one#two"]),
            ("X=\"one\"#two", ["one", "one", "one#two", "one"]),
            ("X='one'#two # note", ["one", "one", "one#two", "one"]),
            ("X=#note", ["", "#note", "", "#note"]),
            ("X=one # two # three", ["one", "one # two", "one", "one"]),
        ] {
            for (runtime, want) in runtimes.into_iter().zip(expected) {
                assert_eq!(value(line, "X", runtime).as_deref(), Some(want), "{line} {runtime:?}");
            }
        }
    }

    #[test]
    fn dollars_in_env_follow_the_site_runtime() {
        let runtimes = [Some(Runtime::Php), Some(Runtime::Go), Some(Runtime::Rust), None];
        for (raw, expected) in [
            (r"pa\$word", [r"pa\$word", "pa$word", "pa$word", r"pa\$word"]),
            ("$NAME", ["$NAME", "shop", "shop", "$NAME"]),
            (r#""\$:$N/${N}""#, ["$:$N/a", "$:a/a", "$:a/a", "$:$N/a"]),
            (
                "$N/${LITERAL}",
                [r"$N/\$:$N/${N}", r"a/\$:$N/${N}", r"a/\$:$N/${N}", r"$N/\$:$N/${N}"],
            ),
            ("$NAME_ID", ["$NAME_ID", "web", "shop_ID", "$NAME_ID"]),
            ("$NAMEx", ["$NAMEx", "shopx", "", "$NAMEx"]),
            ("$MISSING", ["$MISSING", "", "", "$MISSING"]),
            ("$LATER", ["$LATER", "", "", "$LATER"]),
            ("$1", ["$1", "", "", "$1"]),
            ("end$", ["end$", "end$", "end", "end$"]),
        ] {
            let file = format!("NAME=shop\nNAME_ID=web\nN=a\nLITERAL='\\$:$N/${{N}}'\nX={raw}\nLATER=late");
            let actual = runtimes.map(|runtime| value(&file, "X", runtime).unwrap());
            assert_eq!(actual, expected, "{raw}");
        }
    }

    #[test]
    fn rust_reads_escapes_outside_quotes_before_ending_the_value() {
        for (line, expected) in [
            (r"X=pa\\word", Some(r"pa\word")),
            (r"X=pa\'word", Some("pa'word")),
            (r#"X=pa\"word"#, Some("pa\"word")),
            (r"X=pa\nword", Some("pa\nword")),
            (r"X=pa\ word # note", Some("pa word")),
            (r"X=pa\ #word # note", Some("pa #word")),
            (r"X=pa\\ # note", Some("pa\\")),
            (r"X=pa\  # note", Some("pa")),
            (r#"X="pa"\ #word"#, Some("pa #word")),
            (r"X=pa\\$N", Some("pa\\a")),
            (r"X=$N\\n", Some("a\\\n")),
            ("X=pa\\\n", Some("pa")),
            (r"X=pa\", None),
            (r"X=pa\q", None),
            (r"X=pa\#word", None),
            (r"X=pa\\ word", None),
            (r"X=pa\ word more", None),
        ] {
            let file = format!("N=a\n{line}");
            assert_eq!(value(&file, "X", Some(Runtime::Rust)).as_deref(), expected, "{line:?}");
        }
    }

    #[test]
    fn rust_needs_a_separator_before_the_closing_quote_after_a_bare_dollar_name() {
        let read = |raw| value(&format!("NAME=shop\nX=\"{raw}\""), "X", Some(Runtime::Rust));
        assert_eq!(["$NAME", "$", "$1"].map(read), [None, None, None]);
    }

    #[test]
    fn comments_are_removed_before_references_are_filled_in() {
        let file = "NAME='one # two' # note\nX=\"${NAME}\" # ${NAME}\nY='${NAME}' # note";
        for runtime in [Some(Runtime::Php), Some(Runtime::Go), Some(Runtime::Rust), None] {
            assert_eq!(value(file, "X", runtime).as_deref(), Some("one # two"));
            assert_eq!(value(file, "Y", runtime).as_deref(), Some("${NAME}"));
        }
    }

    #[test]
    fn a_hash_in_the_database_address_follows_the_site_runtime() {
        let url = "postgres://shop:one#two@db.example.com/shop";
        for runtime in [Some(Runtime::Php), Some(Runtime::Go), Some(Runtime::Rust), None] {
            for raw in [format!("\"{url}\""), url.to_owned()] {
                let file = format!("DATABASE_URL={raw} # main");
                let address = DatabaseAddress::from_environment(&file, runtime);
                if runtime == Some(Runtime::Php) && raw == url {
                    assert!(address.is_none());
                } else {
                    let address = address.unwrap();
                    assert!(address.password == "one#two" && address.database == "shop");
                }
            }
        }
    }

    #[test]
    fn the_login_is_the_one_that_the_app_uses() {
        for (environment, expected) in [
            (
                "DATABASE_URL=postgres://shop:p%40ss%2F1@127.0.0.1:5432/shop",
                "127.0.0.1\n5432\nshop\nshop\np@ss/1\n\n\n",
            ),
            (
                "DATABASE_URL=\"postgres://shop:one@10.0.0.4/shop?sslmode=verify-full&sslrootcert=/home/a/pg-ca.pem\"\n\
                 DB_URL=\"${DATABASE_URL}\"",
                "10.0.0.4\n5432\nshop\nshop\none\nverify-full\n/home/a/pg-ca.pem\n",
            ),
            (
                "DATABASE_URL=postgres://shop:one@127.0.0.1:5432/shop?host=/var/run/postgresql\n\
                 DB_URL=\"${DATABASE_URL}\"",
                "/var/run/postgresql\n5432\nshop\nshop\none\n\n\n",
            ),
            (
                "DATABASE_URL=postgres://shop:one@%2Fvar%2Frun%2Fpostgresql/shop",
                "/var/run/postgresql\n5432\nshop\nshop\none\n\n\n",
            ),
            (
                "DATABASE_URL=postgres://shop:one@127.0.0.1/shop?host=db.example.com&port=6432",
                "db.example.com\n6432\nshop\nshop\none\n\n\n",
            ),
            // The last of several counts.
            (
                "DATABASE_URL=postgres://shop:one@127.0.0.1/shop?port=6432&host=/tmp&port=5432&host=db.example.com&host=",
                "db.example.com\n5432\nshop\nshop\none\n\n\n",
            ),
            (
                "DATABASE_URL=postgresql://shop:one@[fd00::4]:6432/shop",
                "fd00::4\n6432\nshop\nshop\none\n\n\n",
            ),
            (
                "# DB_PASSWORD=old\nDB_CONNECTION=pgsql\nDB_HOST=db.example.com\nDB_DATABASE=shop\nDB_USERNAME=web\n\
                 DB_PASSWORD='two words $x'",
                "db.example.com\n5432\nshop\nweb\ntwo words $x\n\n\n",
            ),
            (
                "DB_CONNECTION=pgsql\nDB_DATABASE=shop\nDB_USERNAME=web\nDB_PASSWORD=\"a\\\"b\\$c\"",
                "127.0.0.1\n5432\nshop\nweb\na\"b$c\n\n\n",
            ),
            (
                "DATABASE_URL=mysql://shop:one@127.0.0.1/shop\nDB_URL=\"${DATABASE_URL}\"",
                "127.0.0.1\n3306\nshop\nshop\none\n\n\n",
            ),
            (
                "DATABASE_URL=\"mysql://shop:one@203.0.113.9:3306/shop?ssl-mode=verify_identity&ssl-ca=/home/a/ca.pem\"",
                "203.0.113.9\n3306\nshop\nshop\none\nVERIFY_IDENTITY\n/home/a/ca.pem\n",
            ),
            (
                "DB_CONNECTION=mysql\nDB_DATABASE=shop\nDB_USERNAME=web\nMYSQL_ATTR_SSL_CA=/home/a/ca.pem",
                "127.0.0.1\n3306\nshop\nweb\n\nVERIFY_IDENTITY\n/home/a/ca.pem\n",
            ),
        ] {
            assert_eq!(input(environment).as_deref(), Some(expected), "{environment}");
        }
        for none in [
            "",
            "APP_NAME=Shop",
            "DB_CONNECTION=sqlite\nDB_DATABASE=/home/a/x.sqlite",
            "DATABASE_URL=redis://shop:one@127.0.0.1/shop",
            // It would become a second setting of the client.
            "DB_CONNECTION=pgsql\nDB_DATABASE=shop\nDB_USERNAME=web\nDB_PASSWORD=\"a\\nb\"",
            "DB_URL=\"${DB_URL}\"",
        ] {
            assert_eq!(input(none), None, "{none}");
        }
    }

    #[test]
    fn a_socket_is_on_the_server_itself() {
        let local = |url: &str| {
            DatabaseAddress::from_environment(&format!("DATABASE_URL={url}"), Some(Runtime::Php))
                .unwrap()
                .is_local()
        };
        for url in [
            "postgres://shop:one@127.0.0.1:5432/shop",
            "postgres://shop:one@127.0.0.1:5432/shop?host=/var/run/postgresql",
            "postgres://shop:one@db.example.com/shop?host=/var/run/postgresql",
            "postgres://shop:one@%2Fvar%2Frun%2Fpostgresql/shop",
        ] {
            assert!(local(url), "{url}");
        }
        assert!(!local("postgres://shop:one@127.0.0.1:5432/shop?host=db.example.com"));
        assert!(!local("postgres://shop:one@db.example.com/shop?host="));
    }

    #[test]
    fn what_the_database_said_becomes_one_of_a_few_answers() {
        let failed = "psql: error: connection to server at \"127.0.0.1\", port 5432 failed: ";
        for (said, expected) in [
            ("1\n", LoginLook::Ok),
            (
                "FATAL:  password authentication failed for user \"shop\"",
                LoginLook::RefusedPassword,
            ),
            ("fe_sendauth: no password supplied", LoginLook::RefusedPassword),
            (
                "FATAL:  Peer authentication failed for user \"shop\"",
                LoginLook::RefusedPassword,
            ),
            (
                "No such file or directory\n\tIs the server running locally and accepting connections on that socket?",
                LoginLook::NotReachable,
            ),
            ("FATAL:  database \"shop\" does not exist", LoginLook::DoesNotExist),
            ("FATAL:  sorry, too many clients already", LoginLook::TooManyConnections),
            (
                "FATAL:  remaining connection slots are reserved for roles with the SUPERUSER attribute",
                LoginLook::TooManyConnections,
            ),
            ("Connection refused\n\tIs the server running?", LoginLook::NotReachable),
            ("timeout expired", LoginLook::NotReachable),
            ("FATAL:  the database system is starting up", LoginLook::Unknown),
            ("", LoginLook::Unknown),
        ] {
            let output = if said.starts_with('1') {
                said.to_owned()
            } else {
                format!("{failed}{said}")
            };
            assert_eq!(LoginLook::from_psql(&output), expected, "{said}");
        }
        assert_eq!(
            LoginLook::from_psql(""),
            LoginLook::Unknown,
            "a server without the client"
        );
        assert_eq!(
            LoginLook::from_psql("bash: connect: Connection refused\nbash: /dev/tcp/10.0.0.4/5432: Connection refused"),
            LoginLook::NotReachable
        );
    }

    #[test]
    fn what_mysql_said_becomes_one_of_the_same_answers() {
        for (said, expected) in [
            ("1\n", LoginLook::Ok),
            ("mysql: [Warning] Something is old.\n1\n", LoginLook::Ok),
            (
                "ERROR 1045 (28000): Access denied for user 'shop'@'127.0.0.1' (using password: YES)",
                LoginLook::RefusedPassword,
            ),
            (
                "ERROR 1698 (28000): Access denied for user 'shop'@'127.0.0.1'",
                LoginLook::RefusedPassword,
            ),
            ("ERROR 1049 (42000): Unknown database 'shop'", LoginLook::DoesNotExist),
            (
                "ERROR 1130 (HY000): Host '10.0.0.7' is not allowed to connect to this MySQL server",
                LoginLook::DoesNotExist,
            ),
            (
                "ERROR 1040 (08004): Too many connections",
                LoginLook::TooManyConnections,
            ),
            (
                "ERROR 2002 (HY000): Received error packet before completion of TLS handshake. The authenticity of the following error cannot be verified: 1040 - Too many connections",
                LoginLook::TooManyConnections,
            ),
            (
                "ERROR 1226 (42000): User 'shop' has exceeded the 'max_user_connections' resource (current value: 31)",
                LoginLook::TooManyConnections,
            ),
            (
                "ERROR 2003 (HY000): Can't connect to MySQL server on '127.0.0.1:3306' (111)",
                LoginLook::NotReachable,
            ),
            (
                "ERROR 2026 (HY000): SSL connection error: error:0A000086:SSL routines::certificate verify failed",
                LoginLook::Unknown,
            ),
            ("bash: connect: Connection refused", LoginLook::NotReachable),
            ("Connection timed out", LoginLook::NotReachable),
            ("", LoginLook::Unknown),
        ] {
            assert_eq!(LoginLook::from_mysql(said), expected, "{said}");
        }
    }

    #[test]
    fn an_error_is_found_in_the_log_of_every_kind_of_app() {
        for (line, expected) in [
            (
                "[2026-12-24 14:02:11] production.ERROR: SQLSTATE[08006] [7] password authentication failed \
                 {\"exception\":\"[object] (PDOException(code: 7)\"}",
                "SQLSTATE[08006] [7] password authentication failed",
            ),
            (
                "[2026-12-24 14:02:11] production.CRITICAL: Out of space",
                "Out of space",
            ),
            (
                "[24-Dec-2026 14:02:11 UTC] PHP Fatal error:  Allowed memory size of 128 bytes exhausted",
                "PHP Fatal error:  Allowed memory size of 128 bytes exhausted",
            ),
            (
                "2026-12-24T14:02:11.123456Z ERROR shop::db: pool timed out",
                "shop::db: pool timed out",
            ),
            (
                "\u{1b}[2m2026-12-24T14:02:11Z\u{1b}[0m \u{1b}[31mERROR\u{1b}[0m shop: broken",
                "shop: broken",
            ),
            (
                "time=2026-12-24T14:02:11Z level=ERROR msg=\"no database\" user=5",
                "no database",
            ),
            (
                r#"{"message":"Broken\nline two","level":400,"level_name":"ERROR"}"#,
                "Broken",
            ),
            (
                r#"{"timestamp":"x","level":"ERROR","fields":{"message":"no pool"}}"#,
                "no pool",
            ),
            (
                "thread 'main' panicked at src/main.rs:5:9:",
                "thread 'main' panicked at src/main.rs:5:9:",
            ),
            (
                "panic: runtime error: index out of range",
                "panic: runtime error: index out of range",
            ),
        ] {
            assert_eq!(error_in(line).as_deref(), Some(expected), "{line}");
        }
        for line in [
            "[2026-12-24 14:02:11] production.INFO: ERROR budget is fine",
            "[2026-12-24 14:02:11] production.WARNING: slow",
            "#12 /home/shop/vendor/ERROR.php(5): run()",
            "2026-12-24T14:02:11Z  INFO shop: 0 errors",
            "2026-12-24T14:02:11Z  INFO shop: ERROR is a word here",
            r#"{"level":"info","msg":"ERROR"}"#,
            "{not json ERROR",
            "ERRORS: 0",
            "",
        ] {
            assert_eq!(error_in(line), None, "{line}");
        }
    }

    #[test]
    fn states_of_systemd_have_one_meaning_each() {
        for (state, expected) in [
            ("active", Some(UnitState::Running)),
            ("activating", Some(UnitState::Restarting)),
            ("failed", Some(UnitState::Failed)),
            ("inactive", Some(UnitState::Stopped)),
            ("", None),
        ] {
            assert_eq!(UnitState::from_active_state(state), expected);
        }
    }
}
