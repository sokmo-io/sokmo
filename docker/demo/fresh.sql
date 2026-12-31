-- Runs each minute: moves every saved time forward, so that "14 minutes ago" stays 14 minutes ago.
DO $$
DECLARE
  was timestamp;
  is_now timestamp := now() AT TIME ZONE 'utc';
  gap interval;
  c record;
BEGIN
  SELECT at INTO was FROM example_clock FOR UPDATE;
  FOR c IN
    SELECT table_name AS t, data_type AS type,
      string_agg(format('%1$I = %1$I + $1', column_name), ', ') AS sets
    FROM information_schema.columns JOIN information_schema.tables USING (table_schema, table_name)
    WHERE table_schema = 'public' AND table_type = 'BASE TABLE' AND (data_type LIKE 'timestamp%' OR data_type = 'date')
      -- What the running panel keeps for itself has the real time.
      AND table_name NOT IN ('example_clock', 'migrations', 'sessions', 'cache', 'cache_locks', 'jobs', 'failed_jobs',
        'job_batches', 'owner_setups', 'panel_heartbeats', 'panel_releases', 'cloudflare_lists')
    GROUP BY table_name, data_type
  LOOP
    gap := CASE
      WHEN c.type = 'date' THEN date_trunc('day', is_now) - date_trunc('day', was)
      WHEN c.t = 'site_answer_hours' THEN date_trunc('hour', is_now) - date_trunc('hour', was)
      -- A night stays a night: 02:00 in Singapore.
      WHEN c.t IN ('backups', 'backup_plans', 'backup_restores') THEN
        date_trunc('day', is_now - interval '18 hours 10 minutes') - date_trunc('day', was - interval '18 hours 10 minutes')
      ELSE is_now - was END;
    IF gap > interval '0' THEN
      -- In two steps, because one hour must not meet the next one on its way.
      EXECUTE format('UPDATE %I SET %s', c.t, c.sets) USING gap + interval '36500 days';
      EXECUTE format('UPDATE %I SET %s', c.t, c.sets) USING -interval '36500 days';
    END IF;
  END LOOP;
  UPDATE example_clock SET at = is_now;
END $$;
