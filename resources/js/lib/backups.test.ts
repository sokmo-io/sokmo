import { readFileSync } from 'node:fs';

import { expect, it } from 'vite-plus/test';

import type { Backup, BackupSite, NightState } from '@/types/models';
import {
    carriesTime,
    isDatabaseName,
    mysqlByHand,
    postgresByHand,
    causesOf,
    countGroups,
    enoughNights,
    lastNight,
    nightsOf,
    nightsWithout,
    olderCopy,
    reasonOf,
    sizeChange,
    sizesUpTo,
    troubled,
    worst,
} from './backups';
import { formatNear, formatSpan } from './format';

const all = (codes: string): NightState[] =>
    Array.from(
        codes,
        (code) => ({ s: 'saved', f: 'failed', m: 'missed', d: 'due', r: 'running', u: 'unknown' })[code],
    ) as NightState[];

it('counts only nights whose copy should be there', () => {
    expect(lastNight(all('ssfd'))).toBe(2);
    expect(lastNight(all('d'))).toBe(-1);
    expect(nightsWithout(all('sfmd'))).toBe(2);
    expect(nightsWithout(all('fsu'))).toBe(0);
    expect(enoughNights(all('uusfd'))).toBe(false);
    expect(enoughNights(all('uusfs'))).toBe(true);
    expect(worst(all('ssmfs'))).toBe('failed');
    expect(worst([])).toBe('unknown');
});

it('shows a first copy that waits for its turn as one to come', () => {
    const marks = (first?: BackupSite['first']) => nightsOf({ nights: 'ur', first } as BackupSite);
    expect(marks('waiting')).toEqual(['unknown', 'due']);
    expect(marks('copying')).toEqual(['unknown', 'running']);
    expect(marks()).toEqual(['unknown', 'running']);
});

it('compares a copy with the good ones before it', () => {
    const copy = (id: string, more: Partial<Backup> = {}) =>
        ({
            id,
            site_id: 'a',
            status: 'succeeded',
            bytes: 10,
            created_at: `2026-12-${id}T01:00:00Z`,
            ...more,
        }) as Backup;
    const rows = [copy('23'), copy('22'), copy('21', { status: 'failed' }), copy('20'), copy('19', { site_id: 'b' })];
    expect(sizesUpTo(rows[1], rows, 14).map(({ id }) => id)).toEqual(['20', '22']);
    expect(sizeChange(101, 100)).toBeNull();
    expect(sizeChange(85, 100)).toBeNull();
    expect(sizeChange(60, 100)).toBe('40% smaller than the one before');
    expect(sizeChange(240, 100)).toBe('2.4 times the size of the one before');
});

it('finds an older copy only when it can be restored', () => {
    const copy = (id: string, more: Partial<Backup> = {}) =>
        ({
            id,
            site_id: 'a',
            status: 'succeeded',
            storage: 'Offsite',
            created_at: `2026-12-${id}T01:00:00Z`,
            ...more,
        }) as Backup;
    const older = [
        copy('22', { status: 'failed' }),
        copy('21', { storage: null }),
        copy('20', { site_id: 'b' }),
        copy('18'),
        copy('19'),
    ];
    expect(olderCopy(copy('23'), [copy('23'), ...older])?.id).toBe('19');
    expect(olderCopy(copy('23'), [copy('24'), copy('23'), ...older.slice(0, 3)])).toBeUndefined();
});

it('knows which names carry a time', () => {
    expect(carriesTime('shop_restored_20261223_040506')).toBe(true);
    expect(carriesTime('backups/shop.example.com/20261223-040506-abc.dump.age')).toBe(true);
    expect(carriesTime('shop_2026')).toBe(false);
});

it('puts every site into one group, so that all numbers of a night agree', () => {
    const site = (nights: string, more: Partial<BackupSite> = {}) =>
        ({ id: nights, nights, every: 'daily', needs_agent: null, ...more }) as BackupSite;
    const needs_agent = { id: 'a', name: 'web-1', switching: false };
    const sites = [
        site('ssf'),
        site('ssfd'),
        site('ssm'),
        site('ssmr', { needs_agent }),
        // Its schedule is off now, but a copy was due last night.
        site('sfm', { every: 'off' }),
        site('uuu', { every: 'off' }),
        site('uud'),
        site('uuu', { needs_agent }),
        site('sst'),
        site('sss', { other_database: true }),
    ];
    const counts = countGroups(sites);
    expect(counts).toEqual({ other: 1, failed: 2, missed: 3, agent: 1, unplanned: 1, first: 1, covered: 1 });
    const causes = causesOf(sites, { zone: 'UTC', dates: [], reasons: [] });
    const inCauses = (kind: string) =>
        causes.filter((cause) => cause.kind === kind).reduce((sum, cause) => sum + cause.sites.length, 0);
    for (const kind of ['other', 'failed', 'missed', 'agent', 'unplanned', 'first'] as const) {
        expect(inCauses(kind)).toBe(counts[kind]);
    }
    expect(troubled(all('sfmd'))).toBe(2);
});

it('knows the reason of a night by its place, or from a row that came later', () => {
    const nights = { zone: 'UTC', dates: [], reasons: ['The disk is full.'] };
    const site = {
        night_reasons: [
            [3, 0],
            [13, 'The server is away.'],
        ],
    } as BackupSite;
    expect([3, 13, 5].map((night) => reasonOf(site, night, nights))).toEqual([
        'The disk is full.',
        'The server is away.',
        null,
    ]);
});

it('names a near night, and says how long a part of the data is', () => {
    const now = new Date(2026, 11, 23, 10, 0);
    const at = (day: number, hour: number) => new Date(2026, 11, day, hour, 13).toISOString();
    expect(formatNear(at(23, 1), now)).toBe('this morning 01:13');
    expect(formatNear(at(22, 1), now)).toBe('yesterday 01:13');
    expect(formatNear(at(24, 1), now)).toBe('tonight 01:13');
    expect(formatNear(at(12, 1), now)).toBe('12 Dec 01:13');
    // The page still has the time of a minute ago.
    const night = (minute: number) => new Date(2026, 11, 23, 1, minute);
    expect(formatNear(night(43).toISOString(), night(42))).toBe('this morning 01:43');
    expect(formatNear(night(50).toISOString(), night(42))).toBe('tonight 01:50');
    expect(formatSpan(28 * 3_600_000)).toBe('1 day 4\u00a0h');
    expect(formatSpan(149 * 60_000)).toBe('2\u00a0h 29\u00a0min');
});

it('reads a copy only into a database that the same command made', () => {
    for (const program of ['mysql', 'mariadb'] as const) {
        const [make, read, more] = mysqlByHand(program, 'shop.age', 'shop').restore.split(' && ');
        expect(make).toContain('CREATE DATABASE `shop_restored`');
        expect(read).toContain(`| ${program} --binary-mode shop_restored`);
        expect(more).toBeUndefined();
    }
    const steps = postgresByHand('shop.age', 'shop');
    for (const command of [steps.restore, steps.elsewhere]) {
        const [make, read, ...end] = command.split(' && ');
        expect(make).toMatch(/createdb .* shop_restored$/);
        expect(read).toMatch(/pg_restore .*-d shop_restored /);
        expect(end).toEqual(['echo RESTORED']);
    }
});

it('gives the restored database to the login of the site, and closes nothing for longer than the switch', () => {
    const { restore, switchOver, goBack } = postgresByHand('shop.age', 'shop-2');
    expect(restore).toContain('-O shop-2 shop-2_restored');
    expect(restore).toContain('pg_restore --role=shop-2 ');
    for (const command of [switchOver, goBack]) {
        expect(command).toContain('psql -X ');
        // The login comes back as the last thing, and psql goes on to it after an error.
        expect(command).toMatch(/-c 'ALTER ROLE "shop-2" LOGIN'$/);
        expect(command).not.toMatch(/ON_ERROR_STOP|DROP/);
        // Both names in one -c: psql sends that as one transaction.
        expect(command).toMatch(/-c 'SET LOCAL lock_timeout = 10000; ALTER DATABASE [^']+; ALTER DATABASE [^']+'/);
    }
    expect(switchOver).toContain(
        '"shop-2" RENAME TO "shop-2_before"; ALTER DATABASE "shop-2_restored" RENAME TO "shop-2"',
    );
    expect(goBack).toContain('"shop-2" RENAME TO "shop-2_restored"; ALTER DATABASE "shop-2_before" RENAME TO "shop-2"');
});

it('can let the app in after a break without changing any names', () => {
    expect(postgresByHand('shop.age', 'shop-2').login).toBe(`sudo -u postgres psql -X -c 'ALTER ROLE "shop-2" LOGIN'`);
});

it('brings the site up before the deploy', () => {
    const docs = readFileSync('docs/backups.md', 'utf8');
    expect(docs).toContain('`php artisan up` before the deploy in step 6');
});

it('has the same commands as the documentation', () => {
    const flat = (text: string) => text.replaceAll(/\s*\\?\n\s*/g, ' ');
    const docs = flat(readFileSync('docs/backups.md', 'utf8')).replace(/<name_(before|restored)>/g, 'shop_$1');
    const {
        restored: _,
        before: __,
        ...commands
    } = postgresByHand('shop.example.com-20261222-020000.dump.age', 'shop');
    for (const command of Object.values(commands)) expect(docs).toContain(command);
    const mysql = mysqlByHand('mysql', 'shop.example.com-20261222-020000.sql.gz.age', 'shop');
    for (const command of Object.values(mysql)) expect(docs).toContain(command);
});

it('refuses names reserved for database programs, roles and templates', () => {
    const programs = ['postgres', 'mysql', 'mariadb', 'redis', 'valkey'];
    const roles = ['root', 'sokmo', 'sokmo-panel', 'public', 'none', 'all', 'user', 'pg_monitor'];
    const special = ['current_user', 'session_user', 'current_role', 'template0', 'template1'];
    for (const name of [...programs, ...roles, ...special]) expect(isDatabaseName(name), name).toBe(false);
});

it('takes only names that Sokmo gives', () => {
    for (const name of ['shop', 'site_12', 'shop-2', 'shop_example_com']) expect(isDatabaseName(name)).toBe(true);
    for (const name of ['', '2shop', 'Shop', "shop'", 'shop"; DROP', 'shop $(id)', 'a'.repeat(55)])
        expect(isDatabaseName(name)).toBe(false);
});
