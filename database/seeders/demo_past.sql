-- What the server and the sites of the demo leave behind in three months of work.
CREATE TEMP TABLE t0 ON COMMIT DROP AS
-- The backups are of the last night: 02:00 in Singapore.
SELECT n, date_trunc('day', n - interval '18 hours 10 minutes') + interval '18 hours' AS night FROM (SELECT now() AT TIME ZONE 'utc' AS n) now;

-- One day of a server with 2 GB, a reading each five minutes. Busier by day, and never twice the same.
INSERT INTO server_metrics(server_id, captured_at, root_total_bytes, root_used_bytes, root_free_bytes, root_used_percent,
  root_inodes_used_percent, home_same_fs, mem_total_bytes, mem_used_bytes, mem_available_bytes, mem_used_percent,
  swap_total_bytes, swap_used_bytes, swap_used_percent, load_1m, load_5m, load_15m, cpus, reboot_required,
  kernel_running, updates_pending, security_updates_pending, services_need_restart, uptime_seconds)
SELECT s.id, n - (g * 5 || ' minutes')::interval, 50e9, 50e9 * 31 / 100, 50e9 * 69 / 100, 31, 9, true,
  ram, ram * m / 100, ram * (100 - m) / 100, m, 2e9, 0, 0, l, l, l, 1, false, '6.8.0-48-generic', 3, 0, 0, 86400 * 40
FROM t0, servers s, generate_series(0, 287) g,
  LATERAL (SELECT sin(g / 45.8) AS day, abs(hashint4(g * 31) % 1000) / 1000.0 AS noise) hour,
  LATERAL (SELECT (2 * 1024 ^ 3 * 0.97)::bigint AS ram, (46 + 5 * day + 2 * noise)::int AS m,
    (0.22 + 0.08 * day + 0.12 * noise)::numeric(4,2) AS l) v
WHERE s.name = 'sg-prod-1';

-- Ninety days of checks. A few days have a short gap.
INSERT INTO site_uptime_days(site_id, day, checks, passed)
SELECT s.id, (n - (g || ' days')::interval)::date, 1440, CASE WHEN (s.id * 7 + g) % 41 = 0 THEN 1405 ELSE 1440 END
FROM sites s, t0, generate_series(0, 89) g;
INSERT INTO site_monitors(site_id, consecutive_failures, checked_at, created_at, updated_at)
SELECT s.id, 0, n, n, n FROM sites s, t0;

-- The server works with the agent.
UPDATE servers SET ssh_user = 'sokmo', agent_phase = NULL, ssh_private_key = NULL, ssh_public_key = NULL, agent_version = '{{agent}}', os_version = '24.04',
  reached_at = n, next_metrics_at = n + interval '10 years' FROM t0 WHERE name = 'sg-prod-1';
UPDATE sites SET environment_config_keys = '["APP_NAME","APP_ENV","APP_DEBUG","APP_URL","QUEUE_CONNECTION","MAIL_MAILER"]';
UPDATE site_databases SET name = 'site_' || site_id, username = 'site_' || site_id;

INSERT INTO server_updates(server_id, report, answered_at, created_at, updated_at)
SELECT s.id, jsonb_build_object('now', at, 'waiting', '[]'::jsonb, 'old_files', '[]'::jsonb, 'sources', jsonb_build_array(
    jsonb_build_object('kind', 'ubuntu', 'name', 'security.ubuntu.com', 'read_at', at - 2400, 'problem', null),
    jsonb_build_object('kind', 'postgresql', 'name', 'apt.postgresql.org', 'read_at', at - 2400, 'problem', null))), n, n, n
FROM servers s, t0, LATERAL (SELECT extract(epoch FROM now())::bigint AS at) clock WHERE s.name = 'sg-prod-1';
INSERT INTO server_changes(server_id, record, happened_at, checked_at, checked_by_server, automatic, programs, sites, stopped,
  logged_at, created_at, updated_at)
SELECT s.id, g, at, at + interval '1 minute', 1, true, CASE g % 2
    WHEN 0 THEN '[{"source":"openssl","from":"3.0.13-0ubuntu3.6","to":"3.0.13-0ubuntu3.7","packages":2}]'
    ELSE '[{"source":"curl","from":"8.5.0-2ubuntu10.6","to":"8.5.0-2ubuntu10.7","packages":3}]' END::jsonb, 3, '[]', at, at, at
FROM servers s, t0, generate_series(0, 3) g, LATERAL (SELECT n - (g * 6 + 1 || ' days')::interval AS at) time
WHERE s.name = 'sg-prod-1';
INSERT INTO server_securities(server_id, facts, memory, asked_at, looked_at, certificates_at, created_at, updated_at)
SELECT s.id, jsonb_build_object('now', clock.now,
  'sign_in', '{"ports":[22],"penalties":false,"users":[{"user":"root","root":"without-password","password":false},{"user":"sokmo"}]}'::jsonb,
  'keys', '[{"user":"root","fingerprint":"SHA256:example1","kind":"ssh-ed25519","comment":"asyraf@laptop","file":"/root/.ssh/authorized_keys"}]'::jsonb,
  'key_uses', jsonb_build_array(jsonb_build_object('fingerprint', 'SHA256:example1', 'at', clock.now - 90000)),
  'full_rights', '[{"user":"root","through":["user_id"]}]'::jsonb,
  'listeners', '[{"address":"0.0.0.0","port":22,"program":"sshd","user":"root"},{"address":"*","port":80,"program":"caddy","user":"caddy"},
    {"address":"*","port":443,"program":"caddy","user":"caddy"},{"address":"127.0.0.1","port":5432,"program":"postgres","user":"postgres"}]'::jsonb,
  'firewall', '{"active":true,"closed":true,"rules":[{"allow":true,"ports":[22,22],"protocol":"tcp"},
    {"allow":true,"ports":[80,80],"protocol":"tcp"},{"allow":true,"ports":[443,443],"protocol":"tcp"}]}'::jsonb,
  'blocking', '{"running":true,"banned":2,"tries":5,"seconds":3600}'::jsonb,
  'automatic_updates', true, 'restart', '{"waits":false}'::jsonb,
  'sites', (SELECT jsonb_agg(jsonb_build_object('id', x.id, 'user', 'site_' || x.id, 'groups', '[]'::jsonb, 'debug', false,
      'home', jsonb_build_object('path', '/home/site_' || x.id, 'user', 'site_' || x.id, 'group', 'site_' || x.id, 'mode', 488),
      'folder', jsonb_build_object('path', '/home/site_' || x.id || '/' || x.slug, 'user', 'site_' || x.id, 'group', 'site_' || x.id, 'mode', 493),
      'env', jsonb_build_object('path', '/home/site_' || x.id || '/' || x.slug || '/shared/.env', 'user', 'site_' || x.id, 'group', 'site_' || x.id, 'mode', 384)))
    FROM sites x WHERE x.server_id = s.id),
  'certificates', (SELECT jsonb_agg(jsonb_build_object('site', x.id, 'name', x.domain, 'from', clock.now - 2592000,
      'until', clock.now + 5184000, 'issuer', 'Let''s Encrypt', 'trusted', true)) FROM sites x WHERE x.server_id = s.id)),
  '{}', n, n, n, n, n
FROM servers s, t0, LATERAL (SELECT extract(epoch FROM now())::bigint AS now) clock WHERE s.name = 'sg-prod-1';

-- Alerts, a place for the backups, and two weeks of nights.
INSERT INTO notification_channels(team_id, kind, name, target, secrets, events, created_at, updated_at)
SELECT id, 'slack', 'On call', '#on-call', '{{channel}}',
  '["site_down","site_recovered","deploy_failed","deploy_rolled_back","server_down","server_recovered","disk_low","backup_failed"]', n, n
FROM teams, t0;
INSERT INTO storage_connections(team_id, name, endpoint, region, bucket, keys, tested_at, created_at, updated_at)
SELECT id, 'Backups', 'https://s3.example.com', 'ap-southeast-1', 'example-backups', '{{storage}}', n - interval '1 day', n, n FROM teams, t0;
INSERT INTO backup_defaults(team_id, storage_connection_id, every, keep_days, time_zone, chosen_by, created_at, updated_at)
SELECT team_id, id, 'daily', 14, 'Asia/Singapore', 'Asyraf', n, n FROM storage_connections, t0;
INSERT INTO backup_plans(team_id, site_id, storage_connection_id, every, keep_days, time_zone, next_run_at, next_test_at,
  turned_on_at, turned_on_by, created_at, updated_at)
SELECT s.team_id, s.id, c.id, 'daily', 14, 'Asia/Singapore', night + interval '1 day', night + interval '3 days 2 hours', n - interval '30 days', 'Asyraf', n, n
FROM sites s, storage_connections c, t0;
INSERT INTO backups(team_id, site_id, server_id, storage_connection_id, kind, site_name, domain, database_name, actor, status,
  trigger, attempt, public_key, object_key, bytes, postgres_version, started_at, finished_at, restore_tested_at, created_at, updated_at)
SELECT s.team_id, s.id, s.server_id, c.id, 'database', s.name, s.domain, 'site_' || s.id, 'The schedule', 'succeeded', 'schedule', 1,
  'age1example', 'sokmo/backups/' || s.domain || '/' || to_char(at, 'YYYYMMDD-HH24MISS') || '.dump.age',
  ((18e6 + s.id * 7e6) * (1.2 - g * 0.01))::bigint, 18, at, at + interval '24 seconds', CASE WHEN g = 4 THEN at + interval '2 hours' END, at, n
FROM sites s, storage_connections c, t0, generate_series(13, 0, -1) g,
  LATERAL (SELECT night - (g || ' days')::interval + s.id * interval '1 minute' AS at) time ORDER BY at;
INSERT INTO backup_restores(team_id, backup_id, site_id, server_id, site_name, domain, database_name, actor, purpose, status, backup_at,
  backup_bytes, restored_name, bytes, tables, rows, seconds, restored_bytes, sent_at, ready_at, finished_at, created_at, updated_at)
SELECT team_id, id, site_id, server_id, site_name, domain, database_name, 'The schedule', 'weekly_test', 'passed', started_at, bytes, '', bytes,
  24, 48210, 21, bytes * 3, restore_tested_at, restore_tested_at, restore_tested_at, restore_tested_at, restore_tested_at
FROM backups WHERE restore_tested_at IS NOT NULL;
INSERT INTO status_pages(team_id, name, slug, published, created_at, updated_at) SELECT id, 'Example Shop', 'example-shop', true, n, n FROM teams, t0;
INSERT INTO status_page_sites(status_page_id, site_id, public_name, position, created_at, updated_at)
SELECT p.id, s.id, initcap(s.name), row_number() OVER (ORDER BY s.name DESC), n, n FROM status_pages p, sites s, t0 WHERE s.name <> 'admin';

-- The time that `docker/demo/fresh.sql` counts from.
CREATE TABLE example_clock AS SELECT n AS at FROM t0;
