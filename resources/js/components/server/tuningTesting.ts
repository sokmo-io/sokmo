import type { TuningReport } from '@/types/tuning';

/** A server of 4 GB where nothing has to change. */
export const tuned = (more: Partial<TuningReport> = {}): TuningReport => ({
    plan: [],
    stay: [],
    direct: 0,
    back: [],
    changed_since: [],
    run: null,
    problem: null,
    postgres: true,
    memory: { total: 3915, system: 384, databases: 768, two: false, sites: 2763 },
    values: { database_memory: 768, connections: 150, php_processes: 16, php_code_cache: 256 },
    ...more,
});
