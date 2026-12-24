-- Long but believable values on top of the demo data, for scripts/responsive/check.mjs.
-- Only for a throwaway database: psql sokmo_layout -f scripts/responsive/long-values.sql
\set ON_ERROR_STOP on
begin;

create temp table long_project as
with added as (
    insert into projects (team_id, name, created_at, updated_at)
    select team_id, 'Acme Logistics Europe customer support platform', now() at time zone 'utc', now() at time zone 'utc'
    from servers where name = 'sg-prod-1'
    returning id
)
select id from added;

create temp table long_server as
with added as (
    insert into servers (team_id, project_id, name, ip_address, second_ip_address, second_ip_answers, provider, size_label, status,
        provision_step, ssh_private_key, ssh_public_key, private_ip_address, created_at, updated_at)
    select team_id, (select id from long_project), 'acme-logistics-eu-central-production-app-server-01',
        '203.0.113.142', '2001:db8:85a3:8d3:1319:8a2e:370:7348', false, 'hetzner', '32 GB · 16 vCPU · Falkenstein, Germany (FSN1)', 'ready', 8,
        ssh_private_key, ssh_public_key, '10.0.0.12', now() at time zone 'utc' - interval '90 days', now() at time zone 'utc'
    from servers where name = 'sg-prod-1'
    returning id, team_id, project_id
)
select * from added;

insert into servers (team_id, project_id, name, ip_address, provider, size_label, status, provision_step,
    provision_error, ssh_private_key, ssh_public_key, created_at, updated_at)
select team_id, project_id, 'acme-staging-database-and-background-workers', '203.0.113.77', 'digitalocean',
    '8 GB · 4 vCPU · FRA1', 'failed', 4,
    'E: Failed to fetch https://packages.example.com/postgresql/pool/main/p/postgresql-18/postgresql-18_18.1-1_amd64.deb 503 Service Unavailable',
    ssh_private_key, ssh_public_key, now() at time zone 'utc' - interval '2 hours', now() at time zone 'utc'
from servers where name = 'sg-prod-1';

insert into sites (team_id, server_id, project_id, name, slug, domain, repository, branch, runtime, binary_name, port, status,
    setup_status, environment, aliases, queues, workers, created_at, updated_at)
select s.team_id, s.id, s.project_id,
    case when n = 1 then 'customer-support-portal-staging' else 'acme-app-' || n end,
    case when n = 1 then 'customer-support-portal-staging' else 'acme-app-' || n end,
    case when n = 1 then 'customer-support-portal.eu-central.staging.acme-logistics.example.com'
        else 'app-' || n || '.eu-central.acme-logistics.example.com' end,
    'acme-logistics-europe/customer-support-portal-backend',
    case when n = 1 then 'feature/rework-checkout-and-payment-confirmation-emails' else 'main' end,
    case when n % 3 = 0 then 'go' else 'rust' end,
    'customer_support_portal_backend', 9000 + n,
    case when n % 17 = 0 then 'down' when n % 13 = 0 then 'waiting' else 'up' end,
    'ok', (select environment from sites where name = 'shop'),
    case when n = 1 then '["support.acme-logistics.example.com", "customer-support-portal-old-address.acme-logistics.example.com"]'::jsonb
        else '[]'::jsonb end,
    case when n = 1 then '["payment-confirmation-emails", "webhooks", "default"]'::jsonb else '[]'::jsonb end,
    2, now() at time zone 'utc' - interval '60 days', now() at time zone 'utc'
from long_server s, generate_series(1, 40) n;

insert into daemons (site_id, kind, unit_name, status, created_at, updated_at)
select sites.id, kind, sites.slug || '-' || kind || case when kind = 'scheduler' then '.timer' else '.service' end,
    'active', now() at time zone 'utc', now() at time zone 'utc'
from sites join long_server on long_server.id = sites.server_id, unnest(array['web', 'worker', 'scheduler']) kind;

insert into site_databases (site_id, name, username, created_at, updated_at)
select sites.id, replace(slug, '-', '_') || '_production', replace(slug, '-', '_'), now() at time zone 'utc', now() at time zone 'utc'
from sites join long_server on long_server.id = sites.server_id;

insert into health_checks (site_id, status_code, response_ms, checked_at)
select sites.id, case when sites.status = 'down' and n < 6 then 503 else 200 end,
    case when sites.status = 'down' and n < 6 then null else 80 + (sites.id * n) % 1900 end,
    now() at time zone 'utc' - n * interval '1 minute'
from sites, generate_series(1, 60) n where not exists (select from health_checks h where h.site_id = sites.id);

-- 30 days of answer times: up to 32.8 s, a day and a half without checks and an afternoon that failed.
insert into site_answer_hours (site_id, hour, checks, times)
select sites.id, date_trunc('hour', now() at time zone 'utc') - n * interval '1 hour', 60,
    case when n between 100 and 105 then '{}' else (
        select array_agg((case when m % 15 = 0 then 32767 else 900 + (sites.id * m + n * 37) % 9000 end)::smallint)
        from generate_series(1, 60) m
    ) end
from sites, generate_series(0, 719) n
where n not between 9 and 13 and n not between 300 and 335
on conflict (site_id, hour) do update set checks = excluded.checks, times = excluded.times;

insert into site_uptime_days (site_id, day, checks, passed)
select sites.id, current_date - n, 1440, case when n % 11 = 0 then 1302 else 1440 end
from sites, generate_series(0, 89) n on conflict do nothing;

insert into releases (site_id, sha, message, artifact_size_bytes, path, created_at, updated_at)
select sites.id, md5(sites.id || '-' || n) || substr(md5(n::text), 1, 8),
    'fix(checkout): keep the customer''s delivery address and discount code when the payment provider sends them back to an expired session (#' || 4100 + n || ')',
    128400000, '/home/acme/releases/' || n, now() at time zone 'utc' - n * interval '7 hours', now() at time zone 'utc'
from sites join long_server on long_server.id = sites.server_id, generate_series(1, 6) n
where sites.name = 'customer-support-portal-staging' or n < 3;

insert into deployments (team_id, site_id, release_id, trigger, actor, status, cause, findings, started_at, finished_at, created_at, updated_at)
select sites.team_id, sites.id, releases.id,
    case when releases.id % 3 = 0 then 'mcp' when releases.id % 3 = 1 then 'push' else 'manual' end,
    case when releases.id % 3 = 0 then 'Claude Code on the build machine' when releases.id % 3 = 1 then 'GitHub'
        else 'Alexandra Featherstone-Richardson' end,
    case when releases.nth = 2 then 'succeeded' when releases.id % 5 = 0 then 'failed' when releases.id % 7 = 0 then 'rolled_back' else 'succeeded' end,
    null, null,
    releases.created_at, releases.created_at + interval '3 minutes 42 seconds', releases.created_at, releases.created_at
from (select *, row_number() over (partition by site_id order by created_at desc) as nth from releases) releases
join sites on sites.id = releases.site_id join long_server on long_server.id = sites.server_id
order by releases.created_at;

-- The newest that worked: a deploy that went back went back to it.
update sites set current_release_id = (select release_id from deployments
    where site_id = sites.id and status = 'succeeded' order by created_at desc limit 1)
where server_id in (select id from long_server);

insert into deployment_steps (deployment_id, position, key, label, command, status, output, duration_ms, created_at, updated_at)
select d.id, steps.position, steps.key, steps.label, steps.command, steps.status, steps.output || E'\n'
    || 'thread ''main'' panicked at /home/runner/work/customer-support-portal-backend/src/http/handlers/checkout/payment_confirmations.rs:148:37: called `Result::unwrap()` on an `Err` value: PoolTimedOut' || E'\n',
    steps.duration_ms, d.created_at, d.created_at
from deployments d join sites on sites.id = d.site_id and sites.name = 'customer-support-portal-staging'
join deployment_steps steps on steps.deployment_id = (select min(id) from deployments where status = 'rolled_back' and site_id = (select id from sites where name = 'shop'));

insert into server_metrics (server_id, captured_at, root_total_bytes, root_used_bytes, root_free_bytes, root_used_percent,
    root_inodes_used_percent, home_same_fs, mem_total_bytes, mem_used_bytes, mem_available_bytes, mem_used_percent,
    swap_total_bytes, swap_used_bytes, swap_used_percent, load_1m, load_5m, load_15m, cpus, reboot_required,
    reboot_required_packages, kernel_running, updates_pending, security_updates_pending, services_need_restart, uptime_seconds)
select servers.id, now() at time zone 'utc' - n * interval '5 minutes', size.disk, size.disk * 0.78, size.disk * 0.22, 78, 12, true,
    size.ram, size.ram * 0.75, size.ram * 0.25, 75, 4294967296, 1073741824, 25,
    (9.4 + n % 5) * size.cores / 16, 8.7 * size.cores / 16, 7.9 * size.cores / 16, size.cores, true,
    'linux-image-6.17.0-35-generic,libssl3t64,systemd', '6.17.0-35-generic', 143, 27, 12, 7776000
from servers cross join generate_series(0, 287) n
cross join lateral (select split_part(size_label, ' ', 1)::int * 1024 ^ 3 * 0.97 as ram,
    substring(size_label from '(\d+) vCPU')::int as cores,
    case name when 'sg-prod-1' then 53687091200 else 515396075520 end as disk) size
where servers.status = 'ready';

update servers set ssh_user = 'sokmo', agent_version = '0.15.0', host_key = 'ssh-ed25519 AAAAexample',
    host_key_fingerprint = 'SHA256:q1Zx7vR0c3mYt5Kp9LwEo2NfGh8JbUiSdAa4Xy6TzQs', host_key_trusted_at = now() at time zone 'utc' where id in (select id from long_server);
insert into server_updates (server_id, report, answered_at, created_at, updated_at)
select s.id, jsonb_build_object('now', clock.now,
    'sources', jsonb_build_array(
        jsonb_build_object('kind', 'ubuntu', 'name', 'security.ubuntu.com', 'read_at', clock.now - 2400, 'problem', null),
        jsonb_build_object('kind', 'other', 'name', 'packages-mirror.eu-central.acme-logistics.example.com',
            'read_at', clock.now - 900000, 'problem', 'missing')),
    'waiting', '[{"kind": "php", "program": "8.4", "release": "8.4.29", "packages": 14},
        {"kind": "php", "program": "8.5", "release": "8.5.14", "packages": 13},
        {"kind": "postgresql", "program": "18", "release": "18.8", "packages": 2},
        {"kind": "ubuntu_security", "packages": 127}, {"kind": "kernel", "packages": 3}, {"kind": "other", "packages": 143}]'::jsonb,
    'old_files', (select jsonb_agg(jsonb_build_object('kind', case when id % 2 = 0 then 'php_site' else 'site' end, 'site', id,
        'php', id % 4 = 0)) from sites where server_id = s.id)
        || '[{"kind": "postgresql", "unit": "postgresql@18-main.service"}, {"kind": "server", "unit": "dbus.service"},
        {"kind": "service", "unit": "acme-logistics-warehouse-label-printer-connection.service"},
        {"kind": "service", "unit": "redis-server.service"}]'::jsonb),
    now() at time zone 'utc', now() at time zone 'utc', now() at time zone 'utc'
from long_server s, lateral (select extract(epoch from now())::bigint as now) clock;

-- What the server says about its security: several things of one kind, long names, and parts it could not read.
insert into server_securities (server_id, checks, facts, memory, asked_at, looked_at, certificates_at, created_at, updated_at)
select s.id, '[]', jsonb_build_object('now', clock.now,
    'sign_in', '{"ports": [22], "users": [{"user": "root", "root": "yes", "password": true},
        {"user": "sokmo"}, {"user": "acme-logistics-warehouse", "password": true}]}'::jsonb,
    'keys', '[{"user": "root", "fingerprint": "SHA256:q1Zx7vR0c3mYt5Kp9LwEo2NfGh8JbUiSdAa4Xy6TzQs", "kind": "ssh-ed25519",
        "comment": "alexandria.montgomery-fitzgerald@acme-logistics-laptop", "file": "/root/.ssh/authorized_keys"},
        {"user": "root", "fingerprint": "SHA256:Zx7vR0c3mYt5Kp9LwEo2NfGh8JbUiSdAa4Xy6TzQsq1", "kind": "ssh-rsa",
        "comment": "", "file": "/root/.ssh/authorized_keys"}]'::jsonb,
    'key_uses', jsonb_build_array(jsonb_build_object('fingerprint', 'SHA256:q1Zx7vR0c3mYt5Kp9LwEo2NfGh8JbUiSdAa4Xy6TzQs', 'at', clock.now - 90000)),
    'full_rights', '[{"user": "root", "through": ["user_id"]}, {"user": "acme-logistics-warehouse", "through": [{"group": "sudo"}]}]'::jsonb,
    'listeners', (select jsonb_agg(jsonb_build_object('address', '*', 'port', port, 'program', 'warehouse-label', 'user', 'root'))
        from unnest(array[22, 80, 443, 3000, 8080, 8443, 9090, 15672]) port),
    'firewall', jsonb_build_object('active', true, 'closed', true, 'rules', (select jsonb_agg(jsonb_build_object('allow', true,
        'ports', jsonb_build_array(port, port), 'protocol', 'tcp')) from unnest(array[22, 80, 443, 3000, 8080, 8443, 9090, 15672]) port)),
    'blocking', null, 'automatic_updates', true, 'restart', jsonb_build_object('waits', true, 'since', clock.now - 864000),
    'sites', (select jsonb_agg(jsonb_build_object('id', id, 'user', account, 'groups', '[]'::jsonb, 'debug', true,
        'home', jsonb_build_object('path', '/home/' || account, 'user', account, 'group', account, 'mode', 488),
        'folder', jsonb_build_object('path', '/home/' || account || '/' || slug, 'user', account, 'group', account, 'mode', 493),
        'env', jsonb_build_object('path', '/home/' || account || '/' || slug || '/shared/.env', 'user', account, 'group', account, 'mode', 420)))
        from (select *, coalesce(user_name, 'site_' || id) as account from sites) own where server_id = s.id),
    'certificates', (select jsonb_agg(jsonb_build_object('site', id, 'name', domain, 'from', clock.now - 7000000, 'until', clock.now + 700000,
        'issuer', 'Let''s Encrypt', 'trusted', true)) from sites where server_id = s.id)),
    '{}', now() at time zone 'utc', now() at time zone 'utc', now() at time zone 'utc', now() at time zone 'utc', now() at time zone 'utc'
from long_server s, lateral (select extract(epoch from now())::bigint as now) clock;
insert into security_acceptances (server_id, user_id, user_name, kind, subjects, title, reason, until, created_at, updated_at)
select s.id, u.id, u.name, 'open_port', '["8443/tcp"]', 'Port 8443 is open to everyone',
    'The label printers of the warehouse in Frankfurt connect to it, and their maker has no other way to reach them before the spring.',
    now() at time zone 'utc' + interval '90 days', now() at time zone 'utc' - interval '5 days', now() at time zone 'utc'
from long_server s, (select id, name from users order by id limit 1) u;

-- What the server installed: 34 entries, from one package to a night when all sites stopped.
insert into server_changes (server_id, record, happened_at, checked_at, checked_by_server, restarted, automatic, programs,
    more_programs, sites, stopped, more_stopped, services, told_sites, created_at, updated_at)
select s.id, n, at, at, 1, n % 7 = 3, n % 5 <> 1,
    case when n % 7 = 3 and n <> 3 then '[]' when n % 3 = 0 then
        '[{"source": "nginx", "from": "1.30.1-1~noble", "to": "1.30.2-1~noble", "packages": 1},
          {"source": "php8.4", "from": "8.4.28-1+deb", "to": "8.4.29-1+deb", "packages": 14},
          {"source": "postgresql-18", "from": "18.7-1.pgdg24.04+1", "to": "18.8-1.pgdg24.04+1", "packages": 2},
          {"source": "openssl", "from": "3.0.13-0ubuntu3.6", "to": "3.0.13-0ubuntu3.7", "packages": 2},
          {"source": "acme-logistics-warehouse-label-printer-connection", "from": "2026.11.30+build.20261130120000", "to": "2026.12.21+build.20261221084500", "packages": 1},
          {"source": "linux-meta", "from": "6.17.0-35.35", "to": "6.17.0-36.36", "packages": 3}]'
      when n % 3 = 1 then '[{"source": "openssl", "from": "3.0.13-0ubuntu3.6", "to": "3.0.13-0ubuntu3.7", "packages": 2}]'
      else '[{"source": "acme-logistics-warehouse-label-printer-connection", "from": "2026.11.30+build.20261130120000", "to": "2026.12.21+build.20261221084500", "packages": 1}]' end::jsonb,
    case when n = 0 then 38 else 0 end, 36,
    case n when 0 then (select jsonb_agg(jsonb_build_object('id', id, 'name', name)) from sites where server_id = s.id)
      when 3 then (select jsonb_agg(jsonb_build_object('id', id, 'name', name)) from (select id, name from sites where server_id = s.id order by id limit 1) one)
      else '[]' end, 0,
    case n when 3 then '[{"unit": "acme-logistics-warehouse-label-printer-connection.service", "site": null}, {"unit": "redis-server.service", "site": null}]'
      when 4 then '[{"unit": "redis-server.service", "site": null}]' else '[]' end::jsonb, '[]', at, at
from long_server s, generate_series(0, 33) n, lateral (select now() at time zone 'utc' - n * interval '27 hours' - interval '3 hours' as at) time;

insert into audit_logs (team_id, actor_type, actor_name, action, target, result, meta, created_at, updated_at)
select team_id, 'user', 'Alexandra Featherstone-Richardson', 'environment.update',
    'customer-support-portal.eu-central.staging.acme-logistics.example.com', 'succeeded',
    '{"key": "PAYMENT_PROVIDER_WEBHOOK_SIGNING_SECRET", "ip": "2001:db8:85a3:8d3:1319:8a2e:370:7348"}',
    now() at time zone 'utc' - n * interval '19 minutes', now() at time zone 'utc'
from long_server, generate_series(1, 12) n;

insert into access_tokens (team_id, user_id, name, scope, token_hash, created_at, updated_at, expires_at)
select id, (select min(id) from users), 'Continuous integration on the self-hosted build machine', 'deploy', md5('a') || md5('b'),
    now() at time zone 'utc', now() at time zone 'utc', now() at time zone 'utc' + interval '30 days'
from teams limit 1;

insert into ssh_keys (user_id, name, public_key, fingerprint, created_at, updated_at)
select min(id), 'Alexandra’s work laptop (MacBook Pro 16-inch, 2026)',
    'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIExampleExampleExampleExampleExampleExample01', 'SHA256:ExampleExampleExampleExampleExampleExample0',
    now() at time zone 'utc', now() at time zone 'utc' from users;

insert into projects (team_id, name, created_at, updated_at)
select id, 'Acme Logistics Europe customer support and billing', now() at time zone 'utc', now() at time zone 'utc' from teams limit 1;

insert into panel_releases (id, version, notes, published_at, checked_at, created_at, updated_at)
values (1, 'v9.10.11', E'## What changed\n\n- A longer line about the change that people see when they read the notes of this release on a phone.\n- https://github.com/sokmo-io/sokmo/compare/v9.10.10...v9.10.11-with-a-long-address-that-has-no-spaces',
    now() at time zone 'utc', now() at time zone 'utc', now() at time zone 'utc', now() at time zone 'utc')
on conflict (id) do update set version = excluded.version, notes = excluded.notes, published_at = excluded.published_at, checked_at = excluded.checked_at;

insert into status_pages (public_id, team_id, name, slug, published, domain, domain_state, domain_addresses, domain_set_at,
    domain_checked_at, created_at, updated_at)
select '01a29d00-0000-7000-8000-000000000194', id, 'Acme Logistics Europe customer support', 'acme-logistics', true,
    'status.customer-support-portal.eu-central.acme-logistics.example.com', 'elsewhere',
    '["203.0.113.99", "2001:db8:85a3:8d3:1319:8a2e:370:7348"]', now() at time zone 'utc', now() at time zone 'utc',
    now() at time zone 'utc', now() at time zone 'utc'
from teams limit 1;

insert into status_page_sites (status_page_id, site_id, public_name, position, created_at, updated_at)
select status_pages.id, sites.id, 'Customer support portal for partners', row_number() over (order by sites.id),
    now() at time zone 'utc', now() at time zone 'utc'
from status_pages, sites where status_pages.slug = 'acme-logistics' and sites.name in ('shop', 'customer-support-portal-staging');

insert into deployment_changes (deployment_id, source, commits, total, files, settings, created_at, updated_at)
select max(deployments.id), 'listed',
    '[{"sha": "b7e21d0", "title": "Add coupon codes at checkout", "author": "Sam"}, {"sha": "91d4e05", "title": "Check the coupon before the order is paid", "author": "Jo"}]',
    2, '{"app": 6, "pages": 2, "tests": 3, "database": 1, "more": false}',
    '{"keys": [{"name": "COUPON_KEY", "what": "new", "by": "Sam", "agent": false, "at": "2026-12-20T09:00:00Z"}], "more_keys": 0, "php": []}',
    now() at time zone 'utc', now() at time zone 'utc'
from deployments join sites on sites.id = deployments.site_id
where sites.name = 'shop' and deployments.status = 'succeeded';

commit;

-- A few PHP sites, for the filters of the list.
update sites set runtime = 'php', binary_name = 'artisan', php_version = '8.5',
    php_extensions = case when id % 2 = 0 then '{"on": ["imagick", "opentelemetry", "sybase"]}'::jsonb end,
    php_settings = case when id % 3 = 0 then '{"memory": 256, "max_memory": 512, "upload": 200, "more": {"default_socket_timeout": 90}}'
        when id % 3 = 1 then '{"more": {"default_socket_timeout": 90}}' end::jsonb
where name like 'acme-app-%' and id % 5 in (0, 1, 2);
