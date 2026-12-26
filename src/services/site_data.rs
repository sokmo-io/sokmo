//! Read-only socket queries and application commands, always under the validated site account.
use std::time::Duration;

use laravel::str::Uuid;
use sokmo_engine::{
    RemoteCommand, SiteTarget,
    agent::{HELPER, site_database_report},
    database::{DATABASE, DatabaseKind, QUEUE},
    deploy::as_user_prefix,
    look::TRY_LOGIN,
    shell::quote,
};

fn as_site_user(site: &SiteTarget, agent: bool, body: &str) -> String {
    format!("exec {} -c {}", as_user_prefix(!agent, &site.user), quote(body))
}

/// Reads SQL from its input, as the site's own login.
fn psql(site: &SiteTarget) -> String {
    format!(
        "cd / && exec /usr/bin/psql -XAtqw -v ON_ERROR_STOP=1 -h /var/run/postgresql -p 5432 -U {0} -d {0}",
        quote(&site.database)
    )
}

pub enum Report {
    Database,
    Queue,
}

impl Report {
    pub fn command(&self, site: &SiteTarget, kind: DatabaseKind, agent: bool) -> RemoteCommand {
        if kind != DatabaseKind::Postgresql {
            // MySQL lets nobody but root in without a password.
            return site_database_report(site.id, matches!(self, Self::Queue));
        }
        let (key, query) = match self {
            Self::Database => ("site.database.status", DATABASE),
            Self::Queue => ("site.queue.status", QUEUE),
        };
        RemoteCommand {
            key: key.into(),
            script: as_site_user(site, agent, &psql(site)),
            display: "Read site statistics".into(),
            stdin: Some(query.as_bytes().to_vec()),
            // PostgreSQL itself ends a question after 12 seconds.
            timeout: Duration::from_secs(15),
        }
    }
}

/// Which of these databases there are in PostgreSQL on the site's own server, as `name|comment`. Every login may
/// read both. The comment says which site and which job made a copy.
pub fn names(site: &SiteTarget, agent: bool, names: &[&str]) -> RemoteCommand {
    let names: Vec<_> = names.iter().map(|name| format!("'{name}'")).collect();
    RemoteCommand {
        key: "site.database.names".into(),
        script: as_site_user(site, agent, &psql(site)),
        display: "Read the names of the site's databases".into(),
        stdin: Some(
            format!(
                "SET search_path = pg_catalog;\nSELECT datname || '|' || translate(coalesce(shobj_description(oid, \
                 'pg_database'), ''), E'\\n\\r', '  ') FROM pg_database WHERE datname IN ({});\n",
                names.join(",")
            )
            .into_bytes(),
        ),
        timeout: Duration::from_secs(15),
    }
}

/// Signs in to PostgreSQL on the site's own server, as the app would. `host` is an address, or the folder
/// of its socket. [`sokmo_engine::look::LoginLook::from_psql`] reads the answer.
pub fn sign_in(site: &SiteTarget, agent: bool, host: &str, password: &str) -> RemoteCommand {
    let (name, port) = (&site.database, DatabaseKind::Postgresql.port());
    RemoteCommand {
        key: "site.database.sign_in".into(),
        script: as_site_user(site, agent, &format!("cd /\n{TRY_LOGIN}")),
        display: "Sign in to the database as the app".into(),
        // TRY_LOGIN reads seven lines. The last two are about TLS.
        stdin: Some(format!("{host}\n{port}\n{name}\n{name}\n{password}\n\n\n").into_bytes()),
        timeout: Duration::from_secs(10),
    }
}

/// The size of each of these sites' databases in PostgreSQL, as `name|bytes`, in one round trip. The agent
/// knows those in MySQL and MariaDB itself, and asks for 15 seconds at most. A database that does not answer in 5
/// seconds is left out. What came before the time is over counts, so the first of `sites` are the surest.
/// The name in a line is from here and never from the database, whose owner decides what its functions say.
pub fn sizes(sites: &[SiteTarget], agent: bool, mysql: bool) -> RemoteCommand {
    let ask = |site: &SiteTarget| {
        let body = format!(
            "cd / && exec /usr/bin/timeout 5 /usr/bin/psql -XAtqw -v ON_ERROR_STOP=1 -h /var/run/postgresql -p 5432 \
             -U {0} -d {0} -c 'SELECT pg_catalog.pg_database_size(pg_catalog.current_database())'",
            quote(&site.database)
        );
        format!(
            "size=$({}) </dev/null || size=\ncase $size in ''|*[!0-9]*) ;; *) printf '%s|%s\\n' {} \"$size\";; esac\n",
            as_site_user(site, agent, &body),
            quote(&site.database)
        )
    };
    let mut lines = String::new();
    if mysql {
        lines.push_str(&format!("({HELPER} db sizes) </dev/null || :\n"));
    }
    lines.extend(sites.iter().map(ask));
    RemoteCommand {
        key: "site.database.sizes".into(),
        // Linux takes at most 128 KiB in one argument, and a server can have hundreds of sites.
        script: "exec sh".into(),
        display: "Read the sizes of the databases".into(),
        stdin: Some(lines.into_bytes()),
        timeout: Duration::from_secs(120),
    }
}

#[derive(Debug)]
pub struct JobId(String);

impl JobId {
    pub fn parse(value: &str) -> Option<Self> {
        let number = value.len() <= 20 && value.bytes().all(|b| b.is_ascii_digit()) && value.parse::<u64>().is_ok();
        let uuid = value.len() == 36 && value.parse::<Uuid>().is_ok();
        (number || uuid).then(|| Self(value.to_owned()))
    }
}

/// The app's own command line, for a shell that is in its release.
fn program(site: &SiteTarget) -> String {
    match site.php {
        Some(version) => format!("/usr/bin/php{version} artisan"),
        None => format!("./{}", quote(&site.binary_name)),
    }
}

pub fn app_command(site: &SiteTarget, agent: bool, command: sokmo_mcp::AppCommand) -> RemoteCommand {
    let body = format!(
        "set -eu\ncd {}/current\nexec {} {} </dev/null",
        quote(&site.base_dir),
        program(site),
        command.as_str()
    );
    RemoteCommand {
        key: "site.command".into(),
        script: as_site_user(site, agent, &body),
        display: command.as_str().into(),
        stdin: None,
        timeout: Duration::from_secs(20),
    }
}

pub enum QueueAction {
    Retry(JobId),
    RetryAll,
    Forget(JobId),
    Flush,
}

impl QueueAction {
    pub fn key(&self) -> &'static str {
        match self {
            Self::Retry(_) | Self::RetryAll => "site.queue.retry",
            Self::Forget(_) => "site.queue.forget",
            Self::Flush => "site.queue.flush",
        }
    }

    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Retry(id) | Self::Forget(id) => Some(&id.0),
            _ => None,
        }
    }

    pub fn command(&self, site: &SiteTarget, agent: bool) -> RemoteCommand {
        let args = match self {
            Self::Retry(_) => r#"queue:retry "$id""#,
            Self::RetryAll => "queue:retry all",
            Self::Forget(_) => r#"queue:forget "$id""#,
            Self::Flush => "queue:flush",
        };
        let read = if self.id().is_some() { "IFS= read -r id\n" } else { "" };
        let body = format!(
            "set -eu\ncd {}/current\n{read}exec {} {args} </dev/null >/dev/null 2>&1",
            quote(&site.base_dir),
            program(site)
        );
        RemoteCommand {
            key: self.key().into(),
            script: as_site_user(site, agent, &body),
            display: self.key().into(),
            stdin: self.id().map(|id| format!("{id}\n").into_bytes()),
            timeout: Duration::from_secs(60),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target() -> SiteTarget {
        SiteTarget {
            id: 3,
            user: "store".into(),
            database: "store_2".into(),
            domain: "shop.example.com".into(),
            base_dir: "/home/store/shop-example-com".into(),
            runtime: sokmo_engine::Runtime::Go,
            php: None,
            php_settings: Default::default(),
            php_extensions: Default::default(),
            port: 8100,
            health_path: "/up".into(),
            binary_name: "shop".into(),
            aliases: vec![],
            www_redirect: false,
            redirects: Vec::new(),
            arrival: Default::default(),
            protection: Default::default(),
            workers: Default::default(),
        }
    }

    #[test]
    fn app_commands_use_the_current_release_and_site_account_under_both_logins() {
        let mut site = target();
        site.user = "shop".into();
        site.base_dir = "/home/shop/shop-example-com".into();
        site.validate().unwrap();
        for (agent, prefix) in [
            (false, "exec runuser -u shop -- sh"),
            (true, "exec sudo -n -u shop /usr/bin/dash"),
        ] {
            let command = app_command(&site, agent, sokmo_mcp::AppCommand::QueueRestart);
            let body = "set -eu\ncd '/home/shop/shop-example-com'/current\nexec ./'shop' queue:restart </dev/null";
            assert_eq!(command.script, format!("{prefix} -c {}", quote(body)));
            assert!(command.stdin.is_none());
            assert_eq!(command.timeout.as_secs(), 20);
        }
    }

    #[test]
    fn a_php_site_runs_artisan_with_its_own_php() {
        let mut site = target();
        site.runtime = sokmo_engine::Runtime::Php;
        site.php = Some(sokmo_engine::php::PhpVersion::V8_4);
        site.binary_name = "artisan".into();
        site.validate().unwrap();
        let command = app_command(&site, true, sokmo_mcp::AppCommand::MigrateStatus);
        let body = "set -eu\ncd '/home/store/shop-example-com'/current\nexec /usr/bin/php8.4 artisan migrate:status </dev/null";
        assert_eq!(
            command.script,
            format!("exec sudo -n -u store /usr/bin/dash -c {}", quote(body))
        );
        let retry = QueueAction::Retry(JobId::parse("42").unwrap()).command(&site, true);
        assert!(
            retry
                .script
                .contains("exec /usr/bin/php8.4 artisan queue:retry \"$id\" </dev/null")
        );
    }

    #[test]
    fn fixed_reports_use_the_sites_own_socket_role_under_both_logins() {
        let site = target();
        site.validate().unwrap();
        for report in [Report::Database, Report::Queue] {
            let command = report.command(&site, DatabaseKind::Postgresql, true);
            assert!(command.script.starts_with("exec sudo -n -u store /usr/bin/dash -c "));
            assert!(command.script.contains("-h /var/run/postgresql"));
            assert_eq!(command.script.matches("store_2").count(), 2);
            assert!(!command.script.contains("DATABASE_URL"));
            let sql = String::from_utf8(command.stdin.unwrap()).unwrap();
            assert!(sql.contains("READ ONLY"));
            assert!(!sql.contains("store"));
            let root = report.command(&site, DatabaseKind::Postgresql, false);
            assert!(root.script.starts_with("exec runuser -u store -- sh -c "));
            assert_eq!(root.stdin.unwrap(), sql.as_bytes());
        }
    }

    #[test]
    fn the_names_of_databases_are_read_with_the_sites_own_login() {
        let command = names(&target(), true, &["store_2", "store_2_before_20261226_101500"]);
        assert!(command.script.starts_with("exec sudo -n -u store /usr/bin/dash -c "));
        assert_eq!(
            String::from_utf8(command.stdin.unwrap()).unwrap(),
            "SET search_path = pg_catalog;\nSELECT datname || '|' || translate(coalesce(shobj_description(oid, \
             'pg_database'), ''), E'\\n\\r', '  ') FROM pg_database WHERE datname IN \
             ('store_2','store_2_before_20261226_101500');\n"
        );
    }

    #[test]
    fn a_login_is_tried_as_the_site_and_its_password_is_in_no_argument() {
        let site = target();
        for (agent, start) in [
            (true, "exec sudo -n -u store /usr/bin/dash -c "),
            (false, "exec runuser -u store -- sh -c "),
        ] {
            let command = sign_in(&site, agent, "/var/run/postgresql", "secret-word");
            assert!(command.script.starts_with(start));
            assert!(!command.script.contains("secret-word") && !command.display.contains("secret-word"));
            assert_eq!(
                command.stdin.unwrap(),
                b"/var/run/postgresql\n5432\nstore_2\nstore_2\nsecret-word\n\n\n"
            );
        }
    }

    #[test]
    fn the_agent_answers_for_mysql_because_only_root_gets_in_without_a_password() {
        let site = target();
        site.validate().unwrap();
        for (report, word) in [(Report::Database, "status"), (Report::Queue, "queue")] {
            let command = report.command(&site, DatabaseKind::Mysql, true);
            assert_eq!(
                command.script,
                format!("sudo -n /usr/sbin/sokmo-agent db {word} {}", site.id)
            );
            assert!(command.stdin.is_none());
        }
    }

    #[tokio::test]
    async fn the_release_binary_receives_the_action_and_id_as_two_arguments() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let mut site = target();
        site.base_dir = dir.path().display().to_string();
        let current = dir.path().join("current");
        std::fs::create_dir(&current).unwrap();
        let app = current.join(&site.binary_name);
        std::fs::write(&app, "#!/bin/sh\nprintf '%s\\n' \"$@\" > argv\n").unwrap();
        std::fs::set_permissions(app, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut command = QueueAction::Retry(JobId::parse("42").unwrap()).command(&site, true);
        command.script = command.script.replace("sudo -n -u store /usr/bin/dash", "sh");
        let captured = crate::services::commands::capture(&sokmo_engine::LocalRunner::new(), &command)
            .await
            .unwrap();
        assert!(captured.succeeded);
        assert_eq!(
            std::fs::read_to_string(current.join("argv")).unwrap(),
            "queue:retry\n42\n"
        );
    }

    #[test]
    fn single_job_ids_only_reach_one_quoted_argument_over_stdin() {
        for invalid in [
            "",
            "all",
            "-1",
            "+1",
            "--help",
            "3\n4",
            "3;exit",
            "$(id)",
            "999999999999999999999",
        ] {
            assert!(JobId::parse(invalid).is_none());
        }
        for id in ["12345678", "01956f38-89a1-7a30-a636-c31c71176008"] {
            for action in [
                QueueAction::Retry(JobId::parse(id).unwrap()),
                QueueAction::Forget(JobId::parse(id).unwrap()),
            ] {
                let command = action.command(&target(), true);
                assert!(!command.script.contains(id));
                assert!(command.script.contains("IFS= read -r id"));
                assert!(command.script.contains("\"$id\" </dev/null"));
                assert_eq!(command.stdin.unwrap(), format!("{id}\n").as_bytes());
            }
        }
        assert!(
            QueueAction::RetryAll
                .command(&target(), false)
                .script
                .contains("queue:retry all")
        );
        assert!(
            QueueAction::Flush
                .command(&target(), false)
                .script
                .contains("queue:flush </dev/null")
        );
    }
}
