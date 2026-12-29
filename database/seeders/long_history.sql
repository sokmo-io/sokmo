-- A year of work for every site, all of it older than what the pages show first. HISTORY stands
-- for the number of rows for each site. The oldest come first and the sites take turns, as on a real panel:
-- where a row lies in its table decides which plan PostgreSQL takes.
CREATE TEMP TABLE h ON COMMIT DROP AS
SELECT s.id AS site_id, s.team_id, s.server_id, s.name, s.domain, g, (now() AT TIME ZONE 'utc') - interval '40 days' - g * (interval '320 days' / HISTORY) AS at
FROM sites s, generate_series(1, HISTORY) g ORDER BY g DESC, s.id;

INSERT INTO releases(site_id, sha, message, path, created_at, updated_at)
SELECT site_id, md5(site_id || '-' || g), 'Change ' || g, '/home/' || site_id || '/releases/' || g, at, at FROM h;

INSERT INTO deployments(team_id, site_id, release_id, previous_release_id, trigger, actor, status, started_at, finished_at, told_at, created_at, updated_at)
SELECT s.team_id, r.site_id, r.id, lag(r.id) OVER (PARTITION BY r.site_id ORDER BY r.id), 'manual', 'x', CASE WHEN substr(r.message, 8)::int % 20 = 0 THEN 'failed' ELSE 'succeeded' END,
  r.created_at, r.created_at + interval '30 seconds', r.created_at + interval '30 seconds', r.created_at, r.created_at
FROM releases r JOIN sites s ON s.id = r.site_id WHERE r.message LIKE 'Change %' ORDER BY r.id;

INSERT INTO deployment_steps(deployment_id, position, key, label, command, status, duration_ms, created_at, updated_at)
SELECT id, 1, 'download', 'Download', 'x', 'ok', 900, created_at, created_at FROM deployments WHERE actor = 'x';

INSERT INTO audit_logs(team_id, actor_type, actor_name, action, target, result, created_at, updated_at)
SELECT team_id, 'user', 'Mei Tan', 'site.deploy', domain, 'queued', at, at FROM h;

INSERT INTO backups(team_id, site_id, server_id, storage_connection_id, kind, site_name, domain, database_name, actor, status, trigger, attempt, public_key, object_key, bytes, postgres_version, started_at, finished_at, created_at, updated_at)
SELECT b.team_id, b.site_id, b.server_id, b.storage_connection_id, b.kind, b.site_name, b.domain, b.database_name, b.actor, b.status, b.trigger, b.attempt, b.public_key, b.object_key || h.g, b.bytes, b.postgres_version, h.at, h.at, h.at, h.at
FROM h JOIN LATERAL (SELECT * FROM backups WHERE site_id = h.site_id AND status = 'succeeded' ORDER BY id LIMIT 1) b ON true;

-- Restore tests go after 90 days. Here they stay, to see that no page reads them all.
INSERT INTO backup_restores(team_id, site_id, server_id, site_name, domain, database_name, actor, purpose, status, backup_at, backup_bytes, restored_name, tables, rows, seconds, ready_at, finished_at, created_at, updated_at)
SELECT team_id, site_id, server_id, name, domain, 'x', 'The schedule', 'weekly_test', CASE WHEN g % 10 = 0 THEN 'skipped' ELSE 'passed' END, at, 1, '', 12, 3400, 48, CASE WHEN g % 10 <> 0 THEN at END, at, at, at
FROM h WHERE g % 5 = 0;

INSERT INTO notification_deliveries(team_id, channel_id, event, title, message, status, sent_at, created_at, updated_at)
SELECT c.team_id, c.id, 'deploy_failed', 'x', '{"url": null, "text": "x", "facts": [], "title": "x", "severity": "danger"}', 'sent', now() - g * interval '1 hour', now() - g * interval '1 hour', now()
FROM notification_channels c, generate_series(1, 100) g;

-- The week that is kept, a reading every five minutes.
CREATE TEMP TABLE m ON COMMIT DROP AS
SELECT DISTINCT ON (server_id) * FROM server_metrics ORDER BY server_id, captured_at;
DO $$
DECLARE names text;
BEGIN
    SELECT string_agg(quote_ident(attname), ', ') INTO names FROM pg_attribute
    WHERE attrelid = 'server_metrics'::regclass AND attnum > 0 AND NOT attisdropped AND attname NOT IN ('id', 'captured_at');
    EXECUTE format('INSERT INTO server_metrics (%s, captured_at) SELECT %s, m.captured_at - g * interval ''5 minutes''
        FROM m, generate_series(1, 1728) g', names, names);
END $$;

-- Updates and restarts of the servers. The newest ones come from fleet.sql.
INSERT INTO server_changes(server_id, record, happened_at, checked_at, checked_by_server, automatic, programs, sites, stopped, logged_at, created_at, updated_at)
SELECT s.id, 1000 + g, at, at, 1, true, '[{"source":"openssl","from":"3.0.13-0ubuntu3.6","to":"3.0.13-0ubuntu3.7","packages":2}]', 12, '[]', at, at, at
FROM servers s, generate_series(1, HISTORY * 4) g,
  LATERAL (SELECT (now() AT TIME ZONE 'utc') - interval '40 days' - g * interval '6 hours' AS at) time;

INSERT INTO github_deliveries(delivery_id, event, created_at, updated_at)
SELECT gen_random_uuid()::text, 'push', now() - g * interval '1 minute', now() FROM generate_series(1, 40000) g;

-- See fleet.sql.
DO $$ BEGIN
    EXECUTE (SELECT 'ANALYZE ' || string_agg(format('%I.%I', schemaname, tablename), ', ')
             FROM pg_tables WHERE schemaname = current_schema());
END $$;
