-- An example team as large as a real one: 20 servers and 400 sites in five projects. Loaded by
-- `cargo run -- db:seed fleet`, which fills in the {{…}} values. It adds a team and changes no other,
-- in one transaction.
-- Names are unique in a team, so the "same" app on two servers is shop-my, shop-sg and
-- shop-my-staging, from one repository.
SET LOCAL client_min_messages = warning;

INSERT INTO teams(name, created_at, updated_at) VALUES ('Acme', now() AT TIME ZONE 'utc', now() AT TIME ZONE 'utc');
CREATE TEMP TABLE t0 ON COMMIT DROP AS
SELECT (now() AT TIME ZONE 'utc')::timestamp(6) AS n, (SELECT max(id) FROM teams) AS team, {{owner}}::bigint AS owner;
-- Everything below reads the team's own rows through these.
CREATE TEMP VIEW my_projects AS SELECT p.* FROM projects p, t0 WHERE p.team_id = t0.team;
CREATE TEMP VIEW my_servers AS SELECT s.* FROM servers s, t0 WHERE s.team_id = t0.team;
-- Pick examples by their place in this team, even when earlier teams used some ids.
CREATE TEMP VIEW my_sites AS
SELECT s.*, row_number() OVER (ORDER BY s.id) AS place FROM sites s, t0 WHERE s.team_id = t0.team;
CREATE TEMP VIEW my_releases AS SELECT r.* FROM releases r JOIN my_sites s ON s.id = r.site_id;

-- People. They cannot sign in: the password is not a hash of anything.
CREATE TEMP TABLE people ON COMMIT DROP AS
SELECT v AS name, lower(split_part(v, ' ', 1)) || '@acme.example.com' AS email, i
FROM unnest(ARRAY['Mei Tan','Daniel Okafor','Priya Nair','Lucas Moreau','Hanna Lindqvist','Omar Haddad','Sofia Marchetti-Wellington']) WITH ORDINALITY p(v, i);
INSERT INTO users(name, email, password, email_verified_at, current_team_id, created_at, updated_at)
SELECT p.name, p.email, 'x', n, team, n, n FROM people p, t0;
INSERT INTO team_user(team_id, user_id, role, created_at, updated_at, last_active_at)
SELECT team, u.id, (ARRAY['admin','deployer','deployer','viewer'])[1 + p.i % 4], n, n, n - (p.i || ' hours')::interval
FROM t0, people p JOIN users u ON u.email = p.email;
INSERT INTO team_user(team_id, user_id, role, created_at, updated_at) SELECT team, owner, 'owner', n, n FROM t0;
UPDATE users SET current_team_id = team FROM t0 WHERE users.id = owner;

-- Projects
INSERT INTO projects(team_id, name, created_at, updated_at)
SELECT team, p, n, n FROM t0, unnest(ARRAY['Storefront','Client sites','Internal tools','Data platform']) p;

-- Servers: position, name, role, provider, size, project, number of sites
CREATE TEMP TABLE plan(pos int, name text, role text, provider text, size text, project text, sites int) ON COMMIT DROP;
INSERT INTO plan VALUES
 (1,'shop-web-1','app','digitalocean','8 GB · 4 vCPU · SGP1','Storefront',40),
 (2,'shop-web-2','app','digitalocean','8 GB · 4 vCPU · SGP1','Storefront',40),
 (3,'shop-web-3','app','digitalocean','8 GB · 4 vCPU · FRA1','Storefront',36),
 (4,'shop-web-4','app','digitalocean','8 GB · 4 vCPU · NYC3','Storefront',34),
 (5,'shop-db-1','database','digitalocean','16 GB · 4 vCPU · SGP1','Storefront',0),
 (6,'shop-db-2','database','digitalocean','16 GB · 4 vCPU · FRA1','Storefront',0),
 (7,'shop-staging-1','app_database','digitalocean','4 GB · 2 vCPU · SGP1','Storefront',20),
 (8,'shop-workers-1','app','digitalocean','4 GB · 2 vCPU · SGP1','Storefront',12),
 (9,'clients-web-1','app_database','hetzner','16 GB · 8 vCPU · FSN1','Client sites',48),
 (10,'clients-web-2','app_database','hetzner','16 GB · 8 vCPU · FSN1','Client sites',48),
 (11,'clients-web-3','app','hetzner','16 GB · 8 vCPU · HEL1','Client sites',40),
 (12,'clients-db-1','database','hetzner','32 GB · 8 vCPU · HEL1','Client sites',0),
 (13,'clients-legacy-frankfurt-production-2','app_database','aws','8 GB · 2 vCPU · eu-central-1','Client sites',30),
 (14,'clients-staging-1','app_database','hetzner','4 GB · 2 vCPU · FSN1','Client sites',12),
 (15,'tools-1','app_database','vultr','4 GB · 2 vCPU · sgp','Internal tools',14),
 (16,'tools-2','app','vultr','4 GB · 2 vCPU · sgp','Internal tools',10),
 (17,'tools-db-1','database','vultr','4 GB · 2 vCPU · sgp','Internal tools',0),
 (18,'data-api-1','app','google','8 GB · 4 vCPU · asia-southeast1','Data platform',10),
 (19,'data-warehouse-1','database','google','64 GB · 16 vCPU · asia-southeast1','Data platform',0),
 (20,'sandbox-1','app_database','custom','2 GB · 1 vCPU','Default',6);

INSERT INTO servers(team_id, name, ip_address, private_ip_address, provider, size_label, status, provision_step, role, web_server, ssh_user,
  agent_phase, agent_version, os_version, region, host_key, host_key_fingerprint, host_key_trusted_at, reached_at, next_metrics_at,
  metrics_failures, metrics_failed_at, metrics_error, metric_alerts, project_id, created_at, updated_at)
SELECT team, p.name, '203.0.113.' || (10 + p.pos), '10.10.0.' || (10 + p.pos), p.provider, split_part(p.size, ' · ', 1) || ' · ' || split_part(p.size, ' · ', 2), 'ready', 8, p.role,
  CASE WHEN p.pos % 5 = 3 AND p.role <> 'database' THEN 'nginx' ELSE 'caddy' END, 'sokmo',
  'verified', '0.15.0', CASE WHEN p.pos % 3 = 0 THEN '26.04' ELSE '24.04' END, lower(nullif(split_part(p.size, ' · ', 3), '')), 'ssh-ed25519 AAAAexample' || p.pos, 'SHA256:example' || p.pos, n, n, n + interval '10 years',
  CASE WHEN p.pos = 11 THEN 6 ELSE 0 END, CASE WHEN p.pos = 11 THEN n - interval '31 minutes' END,
  CASE WHEN p.pos = 11 THEN 'Connection timed out after 10 seconds.' END,
  CASE WHEN p.pos IN (12, 6) THEN jsonb_build_object('disk', jsonb_build_object('limit', null, 'last', n || 'Z', 'since', (n - interval '3 hours') || 'Z', 'open', true)) ELSE '{}' END::jsonb,
  (SELECT id FROM my_projects WHERE my_projects.name = p.project),
  n - interval '200 days', n
FROM plan p, t0 ORDER BY p.pos;

-- 24 hours of metrics, every 5 minutes
INSERT INTO server_metrics(server_id, captured_at, root_total_bytes, root_used_bytes, root_free_bytes, root_used_percent, root_inodes_used_percent, home_same_fs,
  mem_total_bytes, mem_used_bytes, mem_available_bytes, mem_used_percent, swap_total_bytes, swap_used_bytes, swap_used_percent, load_1m, load_5m, load_15m, cpus,
  reboot_required, kernel_running, updates_pending, security_updates_pending, services_need_restart, uptime_seconds)
SELECT s.id, n - (g * 5 || ' minutes')::interval, 160e9, 160e9 * d / 100, 160e9 * (100 - d) / 100, d, 12, true,
  ram, ram * m / 100, ram * (100 - m) / 100, m, 2e9, 0, 0, l, l, l, cores, p.pos IN (2, 9, 13), '6.8.0-48-generic', p.pos, p.pos % 3, 0, 86400 * 40
FROM t0, generate_series(0, 287) g, plan p JOIN my_servers s ON s.name = p.name,
 -- Busier by day, and never twice the same.
 LATERAL (SELECT sin((g + p.pos * 5) / 45.8) AS day, abs(hashint4(g * 31 + p.pos) % 1000) / 1000.0 AS noise) hour,
 -- Linux keeps a little of the memory for itself.
 LATERAL (SELECT split_part(p.size, ' ', 1)::int * 1024 ^ 3 * 0.97 AS ram, substring(p.size FROM '(\d+) vCPU')::int AS cores) size,
 LATERAL (SELECT CASE p.pos WHEN 12 THEN 94 WHEN 6 THEN 91 WHEN 13 THEN 83 ELSE 25 + (p.pos * 7) % 40 - g * (p.pos % 4) / 200 END AS d,
   (35 + (p.pos * 11) % 40 + 4 * day + 2 * noise)::int AS m,
   ((0.5 + (p.pos % 5) * 0.4 + 0.3 * day + 0.3 * noise + CASE WHEN noise > 0.98 THEN 0.6 ELSE 0 END) * cores / 4)::numeric(4,2) AS l) v
WHERE NOT (p.pos = 11 AND g < 7);

-- Sites: k counts within the family of names
CREATE TEMP TABLE names(family text, k int, name text, domain text, repo text, runtime text) ON COMMIT DROP;
INSERT INTO names
SELECT 'Storefront', row_number() OVER (ORDER BY m.i, a.i) - 1, a.v || '-' || m.v, a.v || '.' || m.v || '.acme-store.example.com', 'acme/' || a.v,
  CASE WHEN a.v IN ('checkout','api','payments','gateway','search') THEN 'rust' WHEN a.v IN ('media','mail','stock','orders') THEN 'go' ELSE 'php' END
FROM unnest(ARRAY['shop','checkout','api','admin','search','media','accounts','payments','orders','stock','reviews','loyalty','mail','gateway']) WITH ORDINALITY a(v, i),
     unnest(ARRAY['my','sg','id','th','vn','ph','jp','au','nz','uk','de','fr','us']) WITH ORDINALITY m(v, i);
INSERT INTO names
SELECT 'Client sites', row_number() OVER (ORDER BY c.i, k.i) - 1, c.v || CASE k.v WHEN 'www' THEN '' ELSE '-' || k.v END,
  CASE k.v WHEN 'www' THEN '' ELSE k.v || '.' END || c.v || '.example.com', 'acme-clients/' || c.v,
  CASE k.v WHEN 'api' THEN 'go' WHEN 'booking' THEN 'rust' ELSE 'php' END
FROM unnest(ARRAY['harbour-dental','northside-dental-clinic','riverside-dental','grand-northern-hotel-conference','lakeview-hotel','old-mill-hotel','bluebird-bakery','corner-bakery','daily-bread-bakery',
 'oakwood-school','st-marys-primary-school','westfield-college','summit-law','carter-and-finch-solicitors','harper-legal','greenleaf-garden-centre','rosewood-florist','evergreen-landscaping',
 'peak-fitness','ironworks-gym','zen-yoga-studio','citywide-plumbing','rapid-electric','bright-spark-electrical','maple-realty','homestead-realty','coastal-property-management','sunrise-travel',
 'wanderlust-travel','island-ferry','first-aid-training','mountain-rescue-charity','harvest-food-bank','atlas-logistics','swift-couriers','metro-parking','vintage-motors','kingsway-motors',
 'pixel-print','paper-and-ink','brewhouse-coffee','roast-and-grind','lighthouse-museum','history-museum-friends','quayside-restaurant']) WITH ORDINALITY c(v, i),
 unnest(ARRAY['www','admin','booking','api']) WITH ORDINALITY k(v, i);
INSERT INTO names SELECT 'Internal tools', i - 1, v, v || '.tools.acme.example.com', 'acme/' || v, (ARRAY['go','rust','php'])[1 + i::int % 3]
FROM unnest(ARRAY['wiki','payroll','time-sheets','expenses','helpdesk','asset-register','door-access','room-booking','intranet','newsletter','recruiting','onboarding','feature-flags','release-notes',
 'link-shortener','image-resizer','pdf-maker','fax-gateway','metrics','error-inbox','cron-watch','backup-browser','audit-export','partner-portal']) WITH ORDINALITY t(v, i);
INSERT INTO names SELECT 'Data platform', i - 1, v, v || '.data.acme.example.com', 'acme/' || v, (ARRAY['rust','go'])[1 + i::int % 2]
FROM unnest(ARRAY['ingest','events-api','reports','exports','forecasts','segments','lookups','quality-checks','data-catalogue','warehouse-query']) WITH ORDINALITY t(v, i);
INSERT INTO names SELECT 'Default', i - 1, v, v || '.sandbox.acme.example.com', 'acme/' || v, (ARRAY['rust','go','php'])[1 + i::int % 3]
FROM unnest(ARRAY['demo-shop','hello','prototype-booking','rust-trial','spike-search','test-queue']) WITH ORDINALITY t(v, i);

INSERT INTO sites(team_id, server_id, project_id, name, slug, domain, repository, branch, runtime, binary_name, port, status, setup_status, user_name, workers, database, database_server_id, database_network, created_at, updated_at)
SELECT team, s.id, s.project_id, x.name, x.name, x.domain, n2.repo, CASE WHEN p.name LIKE '%staging%' THEN 'staging' ELSE 'main' END, n2.runtime, split_part(n2.repo, '/', 2), 8001 + p.i,
  CASE WHEN x.name IN ('checkout-th','stock-vn','vintage-motors-booking','swift-couriers','pdf-maker','harbour-dental-booking') THEN 'down'
       WHEN p.name = 'sandbox-1' OR x.name IN ('image-resizer','quayside-restaurant','quayside-restaurant-admin') THEN 'waiting'
       ELSE 'up' END,
  CASE x.name WHEN 'spike-search' THEN 'failed' ELSE 'ok' END, 'site_' || x.name, 1 + p.i % 3,
  CASE WHEN n2.runtime = 'go' AND p.i % 2 = 0 THEN 'none' WHEN db.id IS NULL OR p.role = 'app_database' THEN 'local' ELSE 'server' END,
  CASE WHEN p.role = 'app' AND NOT (n2.runtime = 'go' AND p.i % 2 = 0) THEN db.id END, CASE WHEN p.role = 'app' AND db.id IS NOT NULL AND NOT (n2.runtime = 'go' AND p.i % 2 = 0) THEN 'private' END,
  n - interval '180 days' + (p.i || ' hours')::interval, n
FROM (SELECT plan.*, g.i, (sum(sites) OVER (PARTITION BY project ORDER BY pos, g.i ROWS UNBOUNDED PRECEDING))::int, (row_number() OVER (PARTITION BY project ORDER BY pos, g.i) - 1)::int AS k
      FROM plan, LATERAL generate_series(0, sites - 1) g(i)) p
JOIN names n2 ON n2.family = p.project AND n2.k = p.k
JOIN my_servers s ON s.name = p.name
CROSS JOIN LATERAL (SELECT CASE WHEN p.name LIKE '%staging%' THEN n2.name || '-staging' ELSE n2.name END AS name,
   CASE WHEN p.name LIKE '%staging%' THEN 'staging.' || n2.domain ELSE n2.domain END AS domain) x
LEFT JOIN LATERAL (SELECT s2.id FROM plan p2 JOIN my_servers s2 ON s2.name = p2.name WHERE p2.project = p.project AND p2.role = 'database' ORDER BY p2.pos OFFSET (CASE WHEN p.project = 'Storefront' THEN p.pos % 2 ELSE 0 END) LIMIT 1) db ON true, t0
-- Without an order PostgreSQL may give the ids to other sites, depending on its row counts.
ORDER BY p.pos, p.i;
UPDATE sites SET setup_error = 'The unit did not start: port 8005 is already in use.', setup_error_code = NULL FROM t0 WHERE team_id = team AND name = 'spike-search';
-- A site can be in another project than its server.
UPDATE sites SET project_id = p.id FROM my_projects p, t0
WHERE sites.team_id = team AND p.name = CASE WHEN sites.name IN ('prototype-booking','newsletter') THEN 'Client sites'
  WHEN sites.name IN ('demo-shop','feature-flags','release-notes','fax-gateway') THEN 'Storefront' END;

-- A few of the PHP sites have an extension or a value of their own.
UPDATE sites SET
  php_version = CASE WHEN place % 6 = 0 THEN '8.3' WHEN place % 3 = 0 THEN '8.4' ELSE '8.5' END,
  php_extensions = CASE
    WHEN name = 'shop-my' THEN jsonb_build_object('on', '["imagick","xdebug"]'::jsonb, 'until', to_char(now() AT TIME ZONE 'UTC' + interval '4 hours', 'YYYY-MM-DD"T"HH24:MI:SS"Z"'))
    WHEN repository = 'acme/shop' THEN '{"on":["imagick"]}'
    WHEN repository = 'acme/accounts' THEN '{"on":["gmp"]}'
    WHEN repository = 'acme/reviews' THEN '{"on":["mongodb"]}'
    WHEN repository = 'acme/loyalty' AND place % 2 = 0 THEN '{"on":["sybase","memcached","msgpack"]}'
    WHEN repository LIKE 'acme-clients/%' AND place % 5 = 0 THEN '{"on":["imagick","soap"]}' END::jsonb,
  php_settings = CASE
    WHEN repository = 'acme/shop' THEN '{"memory":256}'
    WHEN repository = 'acme/admin' AND place % 2 = 0 THEN '{"memory":512,"upload":200,"seconds":120}'
    WHEN repository LIKE 'acme-clients/%' AND place % 7 = 0 THEN '{"upload":128}' END::jsonb
FROM (SELECT id AS site_id, place FROM my_sites) numbered WHERE sites.id = numbered.site_id AND runtime = 'php';

-- What each server says about its updates. Most have nothing to say.
INSERT INTO server_updates(server_id, report, answered_at, created_at, updated_at)
SELECT s.id, jsonb_build_object('now', clock.now, 'sources',
    jsonb_build_array(jsonb_build_object('kind', 'ubuntu', 'name', 'security.ubuntu.com', 'read_at', clock.now - 2400, 'problem', null))
    || CASE WHEN p.role <> 'database' THEN jsonb_build_array(jsonb_build_object('kind', 'php', 'name', 'packages.sury.org',
         'read_at', clock.now - CASE p.pos WHEN 7 THEN 400000 ELSE 2400 END, 'problem', CASE p.pos WHEN 7 THEN 'signature' END)) ELSE '[]' END
    || CASE WHEN p.role <> 'app' THEN jsonb_build_array(jsonb_build_object('kind', 'postgresql', 'name', 'apt.postgresql.org', 'read_at', clock.now - 2400, 'problem', null)) ELSE '[]' END,
  'waiting', CASE p.pos
    WHEN 9 THEN '[{"kind":"php","program":"8.4","release":"8.4.29","packages":14},{"kind":"postgresql","program":"18","release":"18.8","packages":2}]'
    WHEN 12 THEN '[{"kind":"ubuntu_security","packages":4},{"kind":"kernel","packages":3}]'
    WHEN 15 THEN '[{"kind":"other","packages":15}]'
    ELSE '[]' END::jsonb,
  'old_files', CASE p.pos WHEN 4 THEN (SELECT jsonb_agg(jsonb_build_object('kind', 'site', 'site', x.id)) FROM
    (SELECT id FROM my_sites WHERE server_id = s.id AND runtime <> 'php' ORDER BY id LIMIT 6) x) || '[{"kind":"service","unit":"caddy.service"}]' ELSE '[]' END),
  n, n, n
FROM plan p JOIN my_servers s ON s.name = p.name, t0, LATERAL (SELECT extract(epoch FROM now())::bigint AS now) clock;

-- What each server installed in the last weeks. One of them lost sites on the way.
INSERT INTO server_changes(server_id, record, happened_at, checked_at, checked_by_server, automatic, programs, sites, stopped, logged_at, created_at, updated_at)
SELECT s.id, g, at, at + interval '1 minute', 1, true, CASE g % 3
    WHEN 0 THEN '[{"source":"nginx","from":"1.30.1-1~noble","to":"1.30.2-1~noble","packages":2}]'
    WHEN 1 THEN '[{"source":"openssl","from":"3.0.13-0ubuntu3.6","to":"3.0.13-0ubuntu3.7","packages":2},{"source":"curl","from":"8.5.0-2ubuntu10.6","to":"8.5.0-2ubuntu10.7","packages":3}]'
    ELSE '[{"source":"php8.4","from":"8.4.28-1+deb","to":"8.4.29-1+deb","packages":14}]' END::jsonb,
  hosted.sites, CASE WHEN p.pos = 4 AND g = 1 THEN hosted.stopped ELSE '[]' END, at, at, at
FROM plan p JOIN my_servers s ON s.name = p.name, t0, generate_series(0, 1 + p.pos % 6) g,
  LATERAL (SELECT n - (g * 4 + 1 || ' days')::interval AS at) time,
  LATERAL (SELECT count(*)::int AS sites, coalesce(jsonb_agg(jsonb_build_object('id', id, 'name', name)) FILTER (WHERE runtime = 'php'), '[]') AS stopped FROM my_sites WHERE server_id = s.id) hosted;

-- What each server says about its security. A few have something to look at, and one risk is accepted.
INSERT INTO server_securities(server_id, facts, memory, asked_at, looked_at, certificates_at, created_at, updated_at)
SELECT s.id, jsonb_build_object('now', clock.now,
  'sign_in', jsonb_build_object('ports', '[22]'::jsonb, 'penalties', s.os_version = '26.04', 'users', jsonb_build_array(
    jsonb_build_object('user', 'root', 'root', CASE WHEN p.pos IN (9, 15) THEN 'yes' ELSE 'without-password' END, 'password', p.pos IN (9, 15)),
    jsonb_build_object('user', 'sokmo'))),
  'keys', (SELECT jsonb_agg(jsonb_build_object('user', 'root', 'fingerprint', 'SHA256:example' || i, 'kind', 'ssh-ed25519',
    'comment', name, 'file', '/root/.ssh/authorized_keys')) FROM people WHERE i <= 1 + p.pos % 5),
  'key_uses', (SELECT jsonb_agg(jsonb_build_object('fingerprint', 'SHA256:example' || i, 'at', clock.now - i * i * 90000)) FROM people),
  'full_rights', '[{"user":"root","through":["user_id"]}]'::jsonb,
  'listeners', jsonb_build_array('{"address":"0.0.0.0","port":22,"program":"sshd","user":"root"}'::jsonb)
    || CASE WHEN p.role <> 'database' THEN '[{"address":"*","port":80,"program":"caddy","user":"caddy"},{"address":"*","port":443,"program":"caddy","user":"caddy"}]' ELSE '[]' END::jsonb
    || CASE WHEN p.role <> 'app' THEN '[{"address":"127.0.0.1","port":5432,"program":"postgres","user":"postgres"}]' ELSE '[]' END::jsonb
    || CASE WHEN p.pos IN (3, 8, 20) THEN '[{"address":"*","port":8080,"program":"node","user":"root"}]' ELSE '[]' END::jsonb,
  'firewall', jsonb_build_object('active', true, 'closed', true, 'rules',
    (SELECT jsonb_agg(jsonb_build_object('allow', true, 'ports', jsonb_build_array(port, port), 'protocol', 'tcp'))
     FROM unnest(ARRAY[22, 80, 443] || CASE WHEN p.pos IN (3, 8, 20) THEN ARRAY[8080] ELSE ARRAY[]::int[] END) port)),
  'blocking', '{"running":true,"banned":2,"tries":5,"seconds":3600}'::jsonb,
  'automatic_updates', true, 'restart', '{"waits":false}'::jsonb,
  'sites', (SELECT coalesce(jsonb_agg(jsonb_build_object('id', x.id, 'user', 'site_' || x.id, 'groups', '[]'::jsonb, 'debug', p.pos = 16 AND x.first = 1,
      'home', jsonb_build_object('path', '/home/site_' || x.id, 'user', 'site_' || x.id, 'group', 'site_' || x.id, 'mode', 488),
      'folder', jsonb_build_object('path', '/home/site_' || x.id || '/' || x.slug, 'user', 'site_' || x.id, 'group', 'site_' || x.id, 'mode', 493),
      'env', jsonb_build_object('path', '/home/site_' || x.id || '/' || x.slug || '/shared/.env', 'user', 'site_' || x.id, 'group', 'site_' || x.id, 'mode', 384))), '[]')
    FROM (SELECT id, slug, row_number() OVER (ORDER BY id) AS first FROM my_sites WHERE server_id = s.id) x),
  'certificates', (SELECT coalesce(jsonb_agg(jsonb_build_object('site', id, 'name', domain, 'from', clock.now - 2592000, 'until', clock.now + 5184000,
      'issuer', 'Let''s Encrypt', 'trusted', true)), '[]') FROM my_sites WHERE server_id = s.id)),
  '{}', at, at, at, at, at
FROM plan p JOIN my_servers s ON s.name = p.name, t0, LATERAL (SELECT extract(epoch FROM now())::bigint AS now) clock,
  LATERAL (SELECT n - (p.pos * 2 || ' minutes')::interval AS at) time;
INSERT INTO security_acceptances(server_id, user_id, user_name, kind, subjects, title, reason, until, created_at, updated_at)
SELECT s.id, owner, u.name, 'open_port', '["8080/tcp"]', 'Port 8080 is open to everyone', 'The preview for one client. It goes when the shop is live.',
  n + interval '90 days', n - interval '5 days', n - interval '5 days'
FROM my_servers s JOIN t0 ON true JOIN users u ON u.id = owner WHERE s.name = 'sandbox-1';

INSERT INTO daemons(site_id, kind, unit_name, status, created_at, updated_at, last_run_at, last_run_failed, checked_at)
SELECT s.id, k, s.slug || CASE k WHEN 'web' THEN '-web.service' WHEN 'worker' THEN '-worker@.service' ELSE '-scheduler.timer' END, CASE WHEN s.status = 'down' AND k = 'web' THEN 'failed' WHEN s.status = 'waiting' THEN 'inactive' ELSE 'active' END, n, n,
  CASE WHEN k = 'scheduler' AND s.status <> 'waiting' THEN n - interval '40 seconds' END, CASE WHEN k = 'scheduler' THEN false END, n FROM my_sites s, t0, unnest(ARRAY['web','worker','scheduler']) k;
INSERT INTO site_databases(site_id, name, username, created_at, updated_at) SELECT id, replace(slug, '-', '_'), replace(slug, '-', '_'), n, n FROM my_sites, t0 WHERE database <> 'none';

-- Three releases and one old deploy for each site that was deployed
INSERT INTO releases(site_id, sha, message, artifact_size_bytes, path, created_at, updated_at, kept_position)
SELECT s.id, md5(s.name || g) || substr(md5(g || s.name), 1, 8), (ARRAY['Show stock levels on product pages','Fix the total when a coupon and free delivery apply together','Upgrade dependencies','Return 404 for unknown order IDs',
  'Send the booking confirmation from the queue so the page answers faster on slow mail servers','Add coupon codes at checkout','Cache the opening hours','Tidy up the admin menu','Log the request ID','Faster search'])[1 + (s.place + g) % 10],
  9e6 + (s.place % 40) * 1e6, '/home/site/' || s.slug || '/releases/' || md5(s.name || g), n - (g * 9 + s.place % 20 || ' days')::interval, n, g
FROM my_sites s, t0, generate_series(1, 3) g WHERE s.status <> 'waiting';
UPDATE sites s SET current_release_id = r.id FROM my_releases r WHERE r.site_id = s.id AND r.kept_position = 1;
INSERT INTO deployments(team_id, site_id, release_id, trigger, actor, status, started_at, finished_at, created_at, updated_at)
SELECT team, r.site_id, r.id, 'push', 'GitHub', 'succeeded', r.created_at, r.created_at + interval '34 seconds', r.created_at, n FROM my_releases r, t0 WHERE r.kept_position = 1;

-- 60 deploys of the last two days: 3 running, 2 queued, 5 failed, 5 rolled back
CREATE TEMP TABLE recent ON COMMIT DROP AS
SELECT row_number() OVER () AS r, s.id AS site_id, s.current_release_id AS rel, s.name, s.status AS st FROM (SELECT * FROM my_sites WHERE status IN ('up','down') ORDER BY (status = 'down') DESC, md5(name) LIMIT 60) s;
-- What failed, went back or is on its way is newer than the release that runs.
INSERT INTO releases(site_id, sha, message, artifact_size_bytes, path, created_at, updated_at)
SELECT d.site_id, md5(d.name || 'new') || substr(md5(d.name), 1, 8), 'Show the delivery date at checkout', 9e6, '/home/site/' || d.name || '/releases/' || md5(d.name || 'new'), n - (d.r * 45 || ' minutes')::interval, n
FROM recent d, t0 WHERE d.r <= 5 OR d.r BETWEEN 7 AND 16;
INSERT INTO deployments(team_id, site_id, release_id, previous_release_id, trigger, actor, status, started_at, finished_at, created_at, updated_at, restored_healthy)
SELECT team, d.site_id, coalesce(new.id, d.rel), CASE WHEN new.id IS NULL THEN (SELECT id FROM my_releases WHERE site_id = d.site_id AND kept_position = 2) ELSE d.rel END, (ARRAY['push','manual','mcp'])[1 + d.r % 3], (ARRAY['GitHub','Mei Tan','Claude Code'])[1 + d.r % 3], x.status,
  CASE WHEN x.status <> 'queued' THEN x.at END, CASE WHEN x.status NOT IN ('queued','running') THEN x.at + (20 + d.r || ' seconds')::interval END, x.at, n, CASE WHEN x.status = 'rolled_back' THEN true END
FROM recent d LEFT JOIN my_releases new ON new.site_id = d.site_id AND new.kept_position IS NULL, t0, LATERAL (SELECT CASE WHEN d.r BETWEEN 7 AND 9 THEN 'running' WHEN d.r BETWEEN 10 AND 11 THEN 'queued' WHEN d.r <= 5 THEN 'failed' WHEN d.r BETWEEN 12 AND 16 THEN 'rolled_back' ELSE 'succeeded' END AS status,
   CASE WHEN d.r BETWEEN 7 AND 11 THEN n - (d.r || ' seconds')::interval ELSE n - (d.r * 45 || ' minutes')::interval END AS at) x ORDER BY x.at;
UPDATE deployments SET told_at = finished_at WHERE team_id = (SELECT team FROM t0);
UPDATE sites SET status = 'deploying' WHERE id IN (SELECT site_id FROM recent WHERE r BETWEEN 7 AND 9);
INSERT INTO deployment_steps(deployment_id, position, key, label, command, status, output, duration_ms, created_at, updated_at, started_at, finished_at)
SELECT d.id, p.i, p.k, p.l, p.k, CASE WHEN d.status = 'queued' THEN 'pending' WHEN d.status = 'running' THEN CASE WHEN p.i < 3 THEN 'ok' WHEN p.i = 3 THEN 'running' ELSE 'pending' END
   WHEN d.status IN ('failed','rolled_back') AND p.i = 6 THEN 'failed' ELSE 'ok' END, '', 1200, n, n, d.started_at, d.finished_at
FROM deployments d, t0, unnest(ARRAY['download','link_shared','migrate','switch','restart','health_check'], ARRAY['Download the release','Link .env and storage','Run migrations','Switch to the new release','Restart the app and workers','Check the site is up']) WITH ORDINALITY p(k, l, i)
WHERE d.team_id = team AND d.created_at > n - interval '3 days';

-- Health: the 60 checks the panel keeps, 30 days of answer times and 90 days of uptime
INSERT INTO health_checks(site_id, status_code, response_ms, checked_at)
SELECT s.id, CASE WHEN s.status = 'down' AND g < 17 THEN 502 ELSE 200 END, CASE WHEN s.status = 'down' AND g < 17 THEN NULL WHEN s.place % 37 = 0 THEN 1800 + (g * 31) % 400 ELSE 30 + s.place % 160 + (g * 17) % 25 END, n - (g || ' minutes')::interval
FROM my_sites s, t0, generate_series(59, 0, -1) g WHERE s.status <> 'waiting';
-- 41 kinds of day, the last one slow, so that 288,000 hours take seconds.
CREATE TEMP TABLE hours ON COMMIT DROP AS
SELECT kind, h, array_agg((CASE WHEN kind = 40 THEN 1800 + (m * 31 + h * 7) % 400 ELSE 30 + kind * 4 + (m * 17 + h) % 25 + abs(h - 12) END + CASE WHEN m % 19 = 0 THEN 40 + h * 5 ELSE 0 END)::smallint) AS times
FROM generate_series(0, 40) kind, generate_series(0, 23) h, generate_series(1, 60) m GROUP BY kind, h;
INSERT INTO site_answer_hours(site_id, hour, checks, times)
SELECT s.id, at, 60, times FROM t0, generate_series(date_trunc('hour', n - interval '30 days'), date_trunc('hour', n - interval '59 minutes') - interval '1 hour', interval '1 hour') at,
  my_sites s JOIN hours ON kind = CASE WHEN s.place % 37 = 0 THEN 40 ELSE s.place % 160 / 4 END WHERE h = extract(hour FROM at) AND s.status <> 'waiting';
INSERT INTO site_answer_hours(site_id, hour, checks, times)
SELECT site_id, date_trunc('hour', checked_at), count(*), coalesce(array_agg(response_ms::smallint) FILTER (WHERE status_code = 200), '{}') FROM health_checks JOIN my_sites s ON s.id = site_id GROUP BY 1, 2;
INSERT INTO site_uptime_days(site_id, day, checks, passed)
SELECT s.id, (n - (g || ' days')::interval)::date, 1440, CASE WHEN (s.place + g) % 53 = 0 THEN 1405 ELSE 1440 END FROM my_sites s, t0, generate_series(0, 89) g WHERE s.status <> 'waiting';
INSERT INTO site_monitors(site_id, consecutive_failures, failing_since, down_since, created_at, updated_at)
SELECT s.id, CASE WHEN s.status = 'down' THEN 17 ELSE 0 END, CASE WHEN s.status = 'down' THEN n - interval '17 minutes' END, CASE WHEN s.status = 'down' THEN n - interval '15 minutes' END, n, n FROM my_sites s, t0 WHERE s.status <> 'waiting';
INSERT INTO outages(team_id, site_id, started_at, last_failed_at, created_at, updated_at) SELECT team, id, n - interval '17 minutes', n, n, n FROM my_sites, t0 WHERE status = 'down';
INSERT INTO outages(team_id, server_id, started_at, last_failed_at, created_at, updated_at) SELECT team, id, n - interval '31 minutes', n, n, n FROM my_servers, t0 WHERE metrics_failures >= 2;
INSERT INTO outages(team_id, site_id, started_at, last_failed_at, ended_at, created_at, updated_at) SELECT team, id, n - (place % 20 || ' days')::interval - interval '9 minutes', n - (place % 20 || ' days')::interval, n - (place % 20 || ' days')::interval, n, n FROM my_sites, t0 WHERE place % 11 = 0 AND status = 'up';

-- Builds that failed on GitHub, so nothing was deployed: 9 sites
INSERT INTO failed_builds(site_id, github_run_id, github_run_attempt, repository, branch, sha, message, reason, failed_at, created_at, updated_at)
SELECT id, 9000000 + place, 1, lower(repository), branch, md5(name || 'build') || left(md5(name), 8), (ARRAY['Show the delivery date at checkout','Update dependencies','Move the opening hours to the footer of every page, also on the pages for large groups'])[1 + r % 3],
  (ARRAY['failed','failed','timed_out','failed','not_started'])[1 + r % 5], n - (r * 47 || ' minutes')::interval, n, n
FROM (SELECT s.*, row_number() OVER (ORDER BY md5(name)) AS r FROM my_sites s WHERE status = 'up' AND repository IS NOT NULL) s, t0 WHERE r <= 9;

-- Diary: 14 days, about 45 lines a day
INSERT INTO audit_logs(team_id, actor_type, actor_name, action, target, result, meta, created_at, updated_at)
SELECT team, x.t, x.who, x.act, s.domain, CASE WHEN g % 19 = 0 THEN 'failed' ELSE 'succeeded' END, CASE WHEN x.act = 'deploy' THEN jsonb_build_object('sha', left(md5(g::text), 7), 'deployment_id', (SELECT max(id) FROM deployments WHERE site_id = s.id)) END, n - (g * 32 || ' minutes')::interval, n
FROM t0, generate_series(1, 630) g
JOIN LATERAL (SELECT * FROM my_sites ORDER BY md5(name || g % 97) LIMIT 1) s ON true
CROSS JOIN LATERAL (SELECT (ARRAY['github','user','user','agent','sokmo','user','github'])[1 + g % 7] AS t, (ARRAY['GitHub','Mei Tan','Priya Nair','Claude Code','Sokmo','Daniel Okafor','GitHub'])[1 + g % 7] AS who,
   (ARRAY['deploy','site.update','environment.update','deploy','deploy','daemon.restart','deploy'])[1 + g % 7] AS act) x;

-- Tokens: 14, some limited to many sites
INSERT INTO access_tokens(team_id, user_id, name, scope, token_hash, last_used_at, created_at, updated_at, limited_to_sites, expires_at)
SELECT team, owner, v, (ARRAY['read','deploy','admin'])[1 + i % 3], md5(v) || md5(v || 'b'), n - (i || ' hours')::interval, n - interval '40 days', n, i % 2 = 0, CASE WHEN i % 4 = 0 THEN n + interval '20 days' END
FROM t0, unnest(ARRAY['Coding assistant','Deploy bot','Mei laptop','Storefront agent','Client sites agent','Nightly report','Release notes bot','On-call assistant','Priya laptop','Staging deploys','Data platform agent','Uptime export','Contractor (until January)','Grand Northern Hotel support']) WITH ORDINALITY t(v, i) ORDER BY i;
WITH tokens AS (
  SELECT id, name, limited_to_sites, row_number() OVER (ORDER BY id) AS place FROM access_tokens, t0 WHERE team_id = team
)
INSERT INTO access_token_site(access_token_id, site_id)
SELECT t.id, s.id FROM tokens t JOIN my_sites s ON t.limited_to_sites AND
  CASE t.name WHEN 'Storefront agent' THEN s.domain LIKE '%acme-store%' ELSE s.place % 40 = t.place % 40 END;

-- Channels, storage, status pages
INSERT INTO notification_channels(team_id, kind, name, target, secrets, events, created_at, updated_at)
SELECT team, 'email', v, lower(replace(v, ' ', '-')) || '@example.com', '{{channel}}', '["site_down","site_recovered","deploy_failed","deploy_rolled_back","server_down","server_recovered","disk_low","backup_failed","backup_missing","restore_test_failed"]', n, n
FROM t0, unnest(ARRAY['On call','Storefront team','Client sites team','Harbour Dental owner','Grand Northern Hotel IT desk','Data platform','Management summary','Night shift','Deploy log','Contractors','Security','Finance tools']) WITH ORDINALITY t(v, i) ORDER BY i;
WITH channels AS (
  SELECT id, row_number() OVER (ORDER BY id) AS place FROM notification_channels, t0 WHERE team_id = team
)
INSERT INTO notification_deliveries(team_id, channel_id, event, title, message, status, attempts, response_code, error, sent_at, created_at, updated_at)
SELECT team, c.id, 'site_down', s.name || ' is down', jsonb_build_object('title', s.name || ' is down', 'text', s.domain || ' does not answer.', 'severity', 'danger', 'url', null, 'facts', '[]'::jsonb),
  CASE WHEN g % 9 = 0 THEN 'failed' ELSE 'sent' END, 1, 250, CASE WHEN g % 9 = 0 THEN 'The mail server refused the address.' END, n - (g * 20 || ' minutes')::interval, n - (g * 20 || ' minutes')::interval, n
FROM t0, generate_series(1, 120) g JOIN LATERAL (SELECT * FROM my_sites ORDER BY md5(name || g % 40) LIMIT 1) s ON true JOIN LATERAL (SELECT id FROM channels ORDER BY md5(place::text || g) LIMIT 1) c ON true;
INSERT INTO storage_connections(team_id, name, endpoint, region, bucket, prefix, keys, tested_at, test_error, created_at, updated_at)
SELECT team, v, 'https://s3.example.com', 'ap-southeast-1', 'acme-' || lower(replace(v, ' ', '-')), CASE WHEN i % 3 = 0 THEN 'production' END, '{{storage}}', n - interval '1 day', CASE WHEN i = 4 THEN 'The key was refused.' END, n, n
FROM t0, unnest(ARRAY['Backups','Storefront media','Storefront media staging','Client uploads','Client uploads archive 2019 to 2024','Data exports','Invoices','Sandbox','Logs','Museum photo library']) WITH ORDINALITY t(v, i);
-- Backups at night of all but the staging and sandbox sites: 3 that fail, 2 without a good one for days, and one bad night of a server
CREATE TEMP TABLE backed_up ON COMMIT DROP AS
SELECT s.*, c.id AS connection, d.name AS db, CASE WHEN r <= 3 THEN 'failing' WHEN r <= 5 THEN 'late' WHEN r <= 12 THEN 'new' ELSE 'good' END AS look,
  date_trunc('day', n + interval '7 hours') - interval '7 hours' + (r % 240 || ' minutes')::interval AS slot
FROM (SELECT *, row_number() OVER (ORDER BY md5(name)) AS r FROM my_sites WHERE status <> 'waiting' AND name NOT LIKE '%staging%') s
JOIN site_databases d ON d.site_id = s.id, t0, storage_connections c WHERE c.team_id = team AND c.name = 'Backups';
INSERT INTO backup_plans(team_id, site_id, storage_connection_id, every, keep_days, time_zone, next_run_at, next_test_at, test_failing_since, test_failed_told_at, turned_on_at, turned_on_by, failing_since, created_at, updated_at)
SELECT team, id, connection, CASE WHEN r % 9 = 0 THEN 'six_hours' ELSE 'daily' END, CASE WHEN r % 5 = 0 THEN 30 ELSE 14 END, 'Asia/Singapore',
  CASE WHEN slot > n THEN slot ELSE slot + interval '1 day' END, slot + interval '2 hours' + (1 + r % 7) * interval '1 day',
  CASE WHEN r IN (16, 17) THEN slot - interval '1 day' END, CASE WHEN r IN (16, 17) THEN slot - interval '1 day' END, CASE WHEN look = 'new' THEN n - interval '5 minutes' ELSE n - interval '30 days' END, 'Mei Tan', CASE WHEN look = 'failing' THEN slot - interval '1 day' END, n, n
FROM backed_up, t0;
INSERT INTO backup_defaults(team_id, storage_connection_id, every, keep_days, time_zone, chosen_by, created_at, updated_at)
SELECT team, c.id, 'daily', 14, 'Asia/Singapore', 'Mei Tan', n, n FROM t0, storage_connections c WHERE c.team_id = team AND c.name = 'Backups';
INSERT INTO backups(team_id, site_id, server_id, storage_connection_id, kind, site_name, domain, database_name, actor, status, trigger, attempt, public_key, object_key, bytes, postgres_version, error, started_at, finished_at, created_at, updated_at)
SELECT team, b.id, server_id, connection, 'database', name, domain, db, 'The schedule', x.status, 'schedule', CASE WHEN x.status = 'failed' THEN 2 ELSE 1 END, 'age1example',
  'sokmo/backups/' || domain || '/' || to_char(x.at, 'YYYYMMDD-HH24MISS') || '.dump.age',
  CASE WHEN x.status = 'succeeded' THEN ((4e6 + (b.place * 1037389) % 900000000) * (1.2 - g * 0.01) * CASE WHEN b.r % 10 = 3 AND g < 4 THEN 2.4 ELSE 1 END)::bigint END, 18,
  CASE WHEN x.status = 'failed' AND g = 6 THEN 'The server could not send the backup to storage, also after several tries.' WHEN x.status = 'failed' THEN 'pg_dump stopped with an error. Check that PostgreSQL is running.' END,
  x.at, x.at + (20 + b.r % 90 || ' seconds')::interval, x.at, n
FROM backed_up b, t0, generate_series(13, 0, -1) g, LATERAL (SELECT slot - ((g + CASE WHEN slot > n THEN 1 ELSE 0 END) || ' days')::interval AS at,
  CASE WHEN look = 'failing' AND g < 2 OR g = 6 AND b.server_id = (SELECT min(server_id) FROM backed_up) OR (b.r * 13 + g * 7) % 401 = 0 THEN 'failed' ELSE 'succeeded' END AS status) x
WHERE look <> 'new' AND NOT (look = 'late' AND g < 3) AND (b.r * 11 + g * 5) % 997 <> 0 ORDER BY x.at;
-- One restore that waits for its switch, one site that uses the restored database, and one restore at work
INSERT INTO backup_restores(team_id, backup_id, site_id, server_id, site_name, domain, database_name, actor, status, backup_at, backup_bytes, restored_name, kept_name, log, bytes, tables, rows, restored_bytes, live_tables, live_bytes, sent_at, ready_at, switched_at, created_at, updated_at)
SELECT team, k.id, b.id, k.server_id, b.name, b.domain, b.db, 'Mei Tan', CASE b.r WHEN 13 THEN 'ready' WHEN 14 THEN 'live' ELSE 'restoring' END, k.started_at, k.bytes,
  left(b.db, 38) || '_restored_' || day, CASE WHEN b.r = 14 THEN left(b.db, 40) || '_before_' || day END,
  (SELECT jsonb_agg(jsonb_strip_nulls(jsonb_build_object('at', to_char(n - (CASE WHEN b.r = 15 THEN ago - 1540 ELSE ago END) * interval '1 second', 'YYYY-MM-DD"T"HH24:MI:SS"Z"'), 'tone', tone, 'text', line, 'step', step)) ORDER BY ago DESC)
    FROM (VALUES (1620, 'step', 'Opening the backup and looking for free disk space', 'check', 15), (1611, 'step', 'Reading the data into a new database', 'read', 15), (1490, 'step', 'All data is in. Building indexes and checking keys', 'index', 14),
      (1442, 'step', 'Counting the rows of every table', 'count', 14), (1438, 'good', 'All data is in the new database: 64 tables and 1,284,310 rows.', NULL, 14)) l(ago, tone, line, step, until) WHERE b.r <= until)
    || CASE WHEN b.r = 14 THEN jsonb_build_array(jsonb_build_object('at', to_char(n - interval '12 minutes', 'YYYY-MM-DD"T"HH24:MI:SS"Z"'), 'tone', 'good', 'text', 'The site uses the restored database.')) ELSE '[]' END,
  CASE WHEN b.r = 15 THEN k.bytes * 0.62 ELSE k.bytes END, CASE WHEN b.r < 15 THEN 64 END, CASE WHEN b.r < 15 THEN 1284310 END, CASE WHEN b.r < 15 THEN k.bytes * 6 END, 64, k.bytes * 6 + 48000000, NULL,
  CASE WHEN b.r < 15 THEN n - interval '24 minutes' END, CASE WHEN b.r = 14 THEN n - interval '12 minutes' END, n - CASE WHEN b.r = 15 THEN interval '90 seconds' ELSE interval '28 minutes' END, n
FROM t0, backed_up b CROSS JOIN LATERAL (SELECT * FROM backups WHERE site_id = b.id AND status = 'succeeded' ORDER BY id DESC LIMIT 1) k, LATERAL (SELECT to_char(n, 'YYYYMMDD_HH24MISS') AS day) d
WHERE b.r IN (13, 14, 15);
-- A restore test every week: 2 that fail, a full disk that skips them for a month, and now and then a server that is away
INSERT INTO backup_restores(team_id, backup_id, site_id, server_id, site_name, domain, database_name, actor, purpose, status, backup_at, backup_bytes, restored_name, bytes, tables, rows, seconds, restored_bytes, error, sent_at, ready_at, finished_at, created_at, updated_at)
SELECT team, k.id, b.id, b.server_id, b.name, b.domain, b.db, 'The schedule', 'weekly_test', x.status, x.at - interval '2 hours', size.bytes, '', size.bytes,
  CASE WHEN x.status = 'passed' THEN 12 + b.r % 90 END, CASE WHEN x.status = 'passed' THEN 4000 + b.r * 7919 END, 20 + b.r % 400, CASE WHEN x.status = 'passed' THEN size.bytes * 6 END,
  CASE x.status WHEN 'failed' THEN 'The backup needs PostgreSQL extensions that this server does not have. Install them, then try again. Missing: postgis.'
    WHEN 'skipped' THEN 'The server does not have enough free disk space for a second copy of the database. It needs about 48.2 GB free and has 9.7 GB.'
    WHEN 'not_run' THEN 'Sokmo could not reach the server.' END,
  x.at, CASE WHEN x.status = 'passed' THEN x.at + interval '2 minutes' END, x.at + interval '2 minutes', x.at, n
FROM backed_up b, t0, generate_series(7, 0, -1) g, LATERAL (SELECT slot + interval '2 hours' - (1 + (6 - b.r % 7) + g * 7) * interval '1 day' AS at,
  CASE WHEN b.r IN (16, 17) AND g = 0 THEN 'failed' WHEN b.r % 40 = 1 AND g < 4 THEN 'skipped' WHEN (b.r * 7 + g * 3) % 61 = 0 THEN 'not_run' ELSE 'passed' END AS status) x
  LEFT JOIN LATERAL (SELECT id FROM backups WHERE site_id = b.id AND status = 'succeeded' AND started_at < x.at AND started_at > x.at - interval '1 day' ORDER BY id DESC LIMIT 1) k ON true,
  LATERAL (SELECT (4e6 + (b.place * 1037389) % 900000000)::bigint AS bytes) size
WHERE look IN ('good', 'failing') ORDER BY x.at;
UPDATE backups SET restore_tested_at = r.ready_at FROM backup_restores r, t0 WHERE r.backup_id = backups.id AND r.team_id = team AND r.ready_at IS NOT NULL;
INSERT INTO status_pages(team_id, name, slug, published, created_at, updated_at)
SELECT team, v, lower(replace(v, ' ', '-')) || '-x', i % 3 <> 0, n, n FROM t0, unnest(ARRAY['Acme Store','Client sites','Harbour Dental','Grand Northern Hotel','Internal tools','Data platform','Atlas Logistics','Summit Law']) WITH ORDINALITY t(v, i);
INSERT INTO status_page_sites(status_page_id, site_id, public_name, position, group_name, created_at, updated_at)
SELECT p.id, s.id, s.name, row_number() OVER (PARTITION BY p.id ORDER BY s.name), CASE WHEN p.name = 'Acme Store' THEN upper(split_part(s.name, '-', 2)) END, n, n
FROM t0, status_pages p JOIN my_sites s ON CASE p.name WHEN 'Acme Store' THEN s.domain LIKE '%acme-store%' AND s.name NOT LIKE '%staging%' AND s.place % 3 = 0 WHEN 'Client sites' THEN s.repository LIKE 'acme-clients/%' AND s.name NOT LIKE '%-api' AND s.name NOT LIKE '%-admin'
  WHEN 'Internal tools' THEN s.domain LIKE '%tools.acme%' WHEN 'Data platform' THEN s.domain LIKE '%data.acme%' WHEN 'Grand Northern Hotel' THEN s.repository LIKE '%grand-northern%' ELSE s.repository LIKE '%/' || lower(replace(p.name, ' ', '-')) END
WHERE p.team_id = team;
DELETE FROM status_page_sites USING status_pages p, t0 WHERE p.id = status_page_id AND p.team_id = team AND position > 50; -- the panel's limit for one page

DROP VIEW my_releases, my_sites, my_servers, my_projects;
-- A plain ANALYZE also locks tables that all databases share, until the transaction ends.
DO $$ BEGIN
    EXECUTE (SELECT 'ANALYZE ' || string_agg(format('%I.%I', schemaname, tablename), ', ')
             FROM pg_tables WHERE schemaname = current_schema());
END $$;
