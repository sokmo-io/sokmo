//! Read-only socket queries and application commands, always under the validated site account.
use std::time::Duration;

use laravel::str::Uuid;
use sokmo_engine::{RemoteCommand, SiteTarget, deploy::as_user_prefix, shell::quote};

const DATABASE: &str = r"BEGIN READ ONLY;
SET LOCAL search_path = pg_catalog;
WITH tables AS MATERIALIZED (
    SELECT schemaname || '.' || relname AS name, pg_total_relation_size(relid) AS bytes
    FROM pg_stat_user_tables
)
SELECT json_build_object(
    'version', current_setting('server_version_num')::int / 10000,
    'bytes', pg_database_size(current_database()),
    'connections', (SELECT count(*) FROM pg_stat_activity
        WHERE datname = current_database() AND state = 'active' AND pid <> pg_backend_pid()),
    'tables', (SELECT count(*) FROM tables),
    'largest', ARRAY(SELECT row_to_json(t) FROM
        (SELECT * FROM tables WHERE bytes IS NOT NULL ORDER BY bytes DESC, name LIMIT 5) t)
);
COMMIT;
";

// The runner cuts lines at 16 KiB. Split JSON on character boundaries, including for UTF-8 errors.
const QUEUE: &str = r"BEGIN ISOLATION LEVEL REPEATABLE READ, READ ONLY;
SET LOCAL search_path = pg_catalog;
SET LOCAL TIME ZONE 'UTC';
SELECT to_regclass('public.jobs') IS NOT NULL AND to_regclass('public.failed_jobs') IS NOT NULL AS ready \gset
\if :ready
WITH jobs AS (
    SELECT queue, count(*) FILTER (WHERE reserved_at IS NULL) AS pending,
        count(reserved_at) AS reserved, min(created_at) FILTER (WHERE reserved_at IS NULL) AS oldest
    FROM public.jobs GROUP BY queue
), failures AS (
    SELECT queue, count(*) AS failed FROM public.failed_jobs GROUP BY queue
), counts AS (
    SELECT queue, coalesce(pending, 0) AS pending, coalesce(reserved, 0) AS reserved,
        coalesce(failed, 0) AS failed,
        CASE WHEN oldest IS NOT NULL THEN greatest(0, extract(epoch FROM now() - oldest)::bigint) END AS oldest_seconds
    FROM jobs FULL JOIN failures USING (queue) ORDER BY queue
), recent AS MATERIALIZED (
    SELECT id, job_id, queue, failed_at, left(error, 8192) AS error,
        CASE WHEN octet_length(payload) <= 1048576 AND pg_input_is_valid(payload, 'jsonb')
            THEN payload::jsonb END AS data
    FROM public.failed_jobs ORDER BY failed_at DESC, id DESC LIMIT 50
), details AS (
    SELECT job_id, queue, failed_at::timestamptz AS failed_at, error,
        left(coalesce(
            CASE WHEN jsonb_typeof(data->'displayName') = 'string' THEN data->>'displayName' END,
            CASE WHEN jsonb_typeof(data->'display_name') = 'string' THEN data->>'display_name' END,
            CASE WHEN jsonb_typeof(data->'job') = 'string' THEN data->>'job' END,
            'Unknown job'), 512) AS name
    FROM recent ORDER BY failed_at DESC, id DESC
), report AS MATERIALIZED (
    SELECT json_build_object('state', 'ready',
        'queues', ARRAY(SELECT row_to_json(c) FROM counts c),
        'failed', ARRAY(SELECT row_to_json(d) FROM details d))::text AS body
)
SELECT substr(body, pos, 3000) FROM report, generate_series(1, length(body), 3000) pos ORDER BY pos;
\else
SELECT json_build_object('state', 'missing', 'queues', json_build_array(), 'failed', json_build_array());
\endif
COMMIT;
";

pub enum Report {
    Database,
    Queue,
}

impl Report {
    pub fn command(&self, site: &SiteTarget, agent: bool) -> RemoteCommand {
        let (key, query) = match self {
            Self::Database => ("site.database.status", DATABASE),
            Self::Queue => ("site.queue.status", QUEUE),
        };
        let body = format!(
            "cd / && exec /usr/bin/psql -XAtqw -v ON_ERROR_STOP=1 -h /var/run/postgresql -p 5432 -U {0} -d {0}",
            quote(&site.database)
        );
        RemoteCommand {
            key: key.into(),
            script: format!("exec {} -c {}", as_user_prefix(!agent, &site.user), quote(&body)),
            display: "Read site statistics".into(),
            stdin: Some(query.as_bytes().to_vec()),
            timeout: Duration::from_secs(12),
        }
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
            "set -eu\ncd {}/current\n{read}exec ./{} {args} </dev/null >/dev/null 2>&1",
            quote(&site.base_dir),
            quote(&site.binary_name)
        );
        RemoteCommand {
            key: self.key().into(),
            script: format!("exec {} -c {}", as_user_prefix(!agent, &site.user), quote(&body)),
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
            port: 8100,
            health_path: "/up".into(),
            binary_name: "shop".into(),
            aliases: vec![],
            www_redirect: false,
            workers: Default::default(),
        }
    }

    #[test]
    fn fixed_reports_use_the_sites_own_socket_role_under_both_logins() {
        let site = target();
        site.validate().unwrap();
        for report in [Report::Database, Report::Queue] {
            let command = report.command(&site, true);
            assert!(command.script.starts_with("exec sudo -n -u store /usr/bin/dash -c "));
            assert!(command.script.contains("-h /var/run/postgresql"));
            assert_eq!(command.script.matches("store_2").count(), 2);
            assert!(!command.script.contains("DATABASE_URL"));
            let sql = String::from_utf8(command.stdin.unwrap()).unwrap();
            assert!(sql.contains("READ ONLY"));
            assert!(!sql.contains("store"));
            let root = report.command(&site, false);
            assert!(root.script.starts_with("exec runuser -u store -- sh -c "));
            assert_eq!(root.stdin.unwrap(), sql.as_bytes());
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
