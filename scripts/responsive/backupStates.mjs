/** The Backups tab of a site in each state that its first card can have, and for each role. */

const hour = 36e5;
const ago = (hours) => new Date(Date.now() - hours * hour).toISOString();
const day = (nights) => ago(nights * 24).slice(0, 10);

export const backupStates = ({ longSite, shop }, { copy, setup, plan, tests, reason, refused }) => {
    /** Fourteen nights, oldest first, by one letter each. */
    const words = { s: 'saved', t: 'tested', f: 'failed', m: 'missed', r: 'running', d: 'due', u: 'unknown' };
    const nightsOf = (letters, more = {}) =>
        [...letters].map((letter, index) => {
            const good = letter === 's' || letter === 't';
            return {
                date: day(letters.length - 1 - index),
                state: words[letter],
                at: ago((letters.length - 1 - index) * 24 + 2),
                bytes: good ? 690_000_000 + index * 3_400_000 : null,
                seconds: good ? 96 : null,
                copies: good ? 1 : 0,
                failed: letter === 'f' ? 2 : 0,
                reason: letter === 'f' ? reason : null,
                backup_id: good || letter === 'f' ? String(letters.length - 1 - index) : null,
                ...more,
            };
        });
    const rows = Array.from({ length: 14 }, (_, id) => ({
        ...copy,
        id: String(id),
        site_id: 'a',
        bytes: 734_200_000 - id * 3_400_000,
        created_at: ago(id * 24 + 2),
        started_at: ago(id * 24 + 2),
        finished_at: ago(id * 24 + 1.97),
        tested_at: id === 5 ? ago(5 * 24) : null,
        tested_tables: id === 5 ? 1284 : null,
        tested_rows: id === 5 ? 2_481_007 : null,
    }));
    const failed = { ...rows[0], status: 'failed', bytes: null, error: reason, stopped_at: 'bucket' };
    /** The copies that belong to those nights, newest first. */
    const rowsOf = (letters, from = rows) =>
        [...letters].toReversed().flatMap((letter, id) => {
            if (letter === 'f')
                return [
                    { ...failed, id: String(id), created_at: from[id].created_at, started_at: from[id].started_at },
                ];
            return letter === 's' || letter === 't' ? [from[id]] : [];
        });
    const usual = 'ssssssmstssfss';
    const passed = { at: ago(5 * 24), backup_at: ago(5 * 24 + 2), seconds: 72, tables: 1284, rows: 2_481_007 };
    const calm = { ...tests('never'), passed, weeks: tests('passed').weeks };
    const broken = (more) => ({
        ...calm,
        failed: { status: 'failed', at: ago(1), backup_at: ago(2), of_last_good: true, reason, ...more },
        weeks: tests('failed').weeks,
    });
    const backups = {
        plan,
        rows: rowsOf(usual),
        total: 13,
        nights: nightsOf(usual),
        tests: calm,
        disk: null,
        restore: null,
        last_good: rows[0],
        needs_agent: null,
        other_database: null,
        app_key: 'saved',
        can_start: true,
        ...setup,
    };
    const page = (name, more, path = `/sites/${longSite}/backups`) => ({
        name: `site-state-${name}`,
        path,
        open: ['Recovery keys', 'View copy'],
        props: { backups: { ...backups, ...more } },
    });
    const readable = { storage: 'Offsite', bucket: 'acme-backups' };
    const short = rows.map((row) => ({ ...row, ...readable, site_name: 'shop', domain: 'shop.example.com' }));
    return [
        page(
            'safe',
            {
                rows: rowsOf(usual, short),
                last_good: short[0],
                plan: { ...plan, storage_name: 'Offsite' },
                storage: [{ id: 'a', name: 'Offsite', bucket: 'acme-backups', prefix: null }],
            },
            `/sites/${shop}/backups`,
        ),
        page('safe-long', {}),
        { ...page('by-hand', {}), press: ['View copy', 'By hand'] },
        {
            ...page('silent-server', {
                rows: rowsOf(usual).map((row) => ({ ...row, silent_server: 'production-frankfurt-web-server-1' })),
                last_good: { ...rows[0], silent_server: 'production-frankfurt-web-server-1' },
            }),
            press: ['Restore'],
        },
        page('running', { rows: [{ ...rows[0], id: 'now', status: 'running', bytes: 210_000_000 }, ...rowsOf(usual)] }),
        page('six-hours', { plan: { ...plan, every: 'six_hours' }, nights: nightsOf('uuuuuuuussssss', { copies: 4 }) }),
        page('few-nights', { nights: nightsOf('uuuuuuuuuuuuus'), rows: rows.slice(0, 1), total: 1 }),
        page('key', { backup_key: { ...setup.backup_key, downloaded_at: null } }),
        page('key-member', {
            backup_key: { ...setup.backup_key, downloaded_at: null },
            can_download_key: false,
            can_manage: false,
        }),
        page('missed', { nights: nightsOf('ssssssmstssssm'), rows: rowsOf('ssssssmstssssm'), last_good: rows[1] }),
        page('failed', {
            nights: nightsOf('ssssssmstsssff'),
            rows: rowsOf('ssssssmstsssff'),
            last_good: rows[2],
            plan: { ...plan, state: 'problem', failing: true, keeps_old: 'backup' },
        }),
        page('refused', {
            nights: nightsOf('ssssssmstsssff').map((night) => (night.reason ? { ...night, reason: refused } : night)),
            rows: rowsOf('ssssssmstsssff').map((row) => (row.error ? { ...row, error: refused } : row)),
            last_good: rows[2],
            plan: { ...plan, state: 'problem', failing: true, failing_because: refused, keeps_old: 'backup' },
        }),
        page('refused-elsewhere', {
            rows: rowsOf(usual).map((row, id) => (id === 0 ? { ...row, ...readable } : row)),
            last_good: { ...rows[0], ...readable },
            plan: { ...plan, state: 'problem', failing: true, failing_because: refused, keeps_old: 'backup' },
        }),
        page('refused-today', {
            rows: [{ ...failed, ...readable, id: 'later', error: refused, started_at: null }, ...rowsOf(usual)],
            nights: nightsOf(usual).map((night, id, all) => (id === all.length - 1 ? { ...night, failed: 1 } : night)),
        }),
        {
            // The bucket said no before the server began: nothing was read.
            ...page('refused-unstarted', {
                rows: rowsOf(usual).map((row) => (row.error ? { ...row, error: refused, started_at: null } : row)),
            }),
            press: [', failed'],
        },
        page('broken-refused', {
            nights: nightsOf('ssssssmstsssff').map((night) => (night.reason ? { ...night, reason: refused } : night)),
            rows: rowsOf('ssssssmstsssff').map((row) => (row.error ? { ...row, error: refused } : row)),
            last_good: rows[2],
            tests: broken({ of_last_good: false, backup_at: ago(74) }),
            plan: { ...plan, state: 'problem', failing: true, failing_because: refused, keeps_old: 'restore_test' },
        }),
        page('broken', { tests: broken({}), plan: { ...plan, keeps_old: 'restore_test' } }),
        page('broken-untestable', {
            tests: {
                ...broken({ of_last_good: false, backup_at: ago(26) }),
                next_at: ago(-60),
                refused: 'The backup comes from a newer MySQL than this server has. Restore it on a newer server.',
            },
        }),
        page('broken-older', { tests: broken({ of_last_good: false, backup_at: ago(26) }) }),
        page('outside', {
            rows: rows.map((row) => ({ ...row, storage: null })),
            last_good: { ...rows[0], storage: null },
        }),
        page('other', {
            other_database:
                'The app uses another database. Sokmo backs up customer_support_portal_staging_production, not that one.',
        }),
        page('unopened', {
            tests: tests('never'),
            rows: rows.slice(0, 5),
            total: 5,
            nights: nightsOf('uuuuuuuuusssss'),
        }),
        page('overdue', { tests: { ...calm, overdue: true, passed: { ...passed, at: ago(30 * 24) } } }),
        page('overdue-viewer', {
            tests: { ...calm, overdue: true, passed: { ...passed, at: ago(30 * 24) } },
            can_start: false,
            can_manage: false,
            can_download_key: false,
        }),
        page('unplanned', { plan: null }),
        page('agent', { needs_agent: { id: 'a', name: 'production-frankfurt-web-server-1', switching: false } }),
        { ...page('app-key-server', { app_key: 'server' }), press: ['Recovery keys'] },
        { ...page('keys', {}), press: ['Recovery keys'] },
        {
            ...page('keys-missing', { backup_key: null, rows: [], last_good: null, nights: [], total: 0, plan: null }),
            press: ['Recovery keys'],
        },
        page('deployer', { can_manage: false, can_download_key: false }),
        page('viewer', { can_start: false, can_manage: false, can_download_key: false }),
        page('viewer-missed', {
            nights: nightsOf('ssssssmstssssm'),
            rows: rowsOf('ssssssmstssssm'),
            last_good: rows[1],
            can_start: false,
            can_manage: false,
            can_download_key: false,
        }),
    ];
};
