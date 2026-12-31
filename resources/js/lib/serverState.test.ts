import { expect, it } from 'vite-plus/test';

import type { DiskOutlook, ServerReading, SiteUnit } from '@/types/models';

import { countSites, listedOf, serverAnswer, STALE_MS } from './serverState';

const site = (name: string, changes: Partial<SiteUnit> = {}): SiteUnit => ({
    id: name,
    name,
    domain: `${name}.example.com`,
    runtime: 'rust',
    status: 'up',
    response_ms: 80,
    ...changes,
});
const web = { name: 'web', open_alerts: [] as string[] };
const fine: DiskOutlook = { used_percent: 40, almost_full: false };
const ago = (ms: number) => new Date(Date.now() - ms).toISOString();
const reading = (changes: Partial<ServerReading> = {}): ServerReading => ({ at: ago(60_000), ...changes });
const look = (...facts: Parameters<typeof serverAnswer>) => {
    const { trouble, look, sentence } = serverAnswer(...facts);
    return [trouble, look.tone, look.label, sentence];
};

it('says the worst thing first', () => {
    const sites = [site('shop', { status: 'down' }), site('blog', { response_ms: 2000 })];
    const full: DiskOutlook = { used_percent: 94, almost_full: true };
    const silent = { ...web, unreachable_since: '2026-12-22T09:00:00Z', open_alerts: ['Disk'] };
    expect(look(silent, sites, full)).toEqual(['silent', 'bad', 'Does not answer', 'web does not answer']);
    expect(look({ ...web, open_alerts: ['Disk'] }, sites, full)).toEqual([
        'disk',
        'bad',
        'Disk almost full',
        'The disk is 94% full',
    ]);
    expect(look({ ...web, open_alerts: ['Memory'] }, sites, fine)).toEqual([
        'down',
        'bad',
        '1 site is down',
        '1 of 2 sites is down',
    ]);
    expect(look({ ...web, open_alerts: ['Memory', 'Disk'] }, sites.slice(1), fine)).toEqual([
        'alerts',
        'warn',
        'Works, 2 readings are high',
        'Memory and disk need a look',
    ]);
    expect(look(web, sites.slice(1), fine)).toEqual(['slow', 'warn', 'Works, 1 site is slow', 'blog is slow']);
});

it('counts a site once, whatever is wrong with it', () => {
    const failed = site('api', { deploy_failed: true });
    expect(look(web, [failed], fine)[2]).toBe('Works, 1 deploy failed');
    expect(look(web, [failed, site('blog', { response_ms: 2000 })], fine)[2]).toBe('Works, 2 sites need a look');
    const both = serverAnswer(web, [site('blog', { response_ms: 2000, deploy_failed: true })], fine);
    expect([both.trouble, both.sites.length]).toEqual(['slow', 1]);
    expect(look(web, [site('shop', { status: 'down' })], fine).slice(2)).toEqual(['1 site is down', 'shop is down']);
});

it('is quiet while all is well', () => {
    expect(look(web, [site('shop')], fine, reading({ uptime_seconds: 41 * 86_400 }))).toEqual([
        null,
        'ok',
        'Works',
        'Works well, for 41 days without a restart',
    ]);
    expect(look(web, [site('shop', { status: 'waiting', response_ms: undefined })], fine, reading())[3]).toBe(
        'Works well',
    );
    // Old enough that a check failed since, and the server may have started again.
    const before = reading({ at: ago(7 * 60_000), uptime_seconds: 41 * 86_400 });
    expect(look(web, [site('shop')], fine, before)[3]).toBe('Works well');
    // No reading yet.
    expect(look(web, [], null)[2]).toBe('Ready');
});

it('says that the readings are old only when nothing else is wrong', () => {
    const old = reading({ at: ago(46 * 60_000) });
    expect(look(web, [site('shop')], fine, old)).toEqual([
        'stale',
        'warn',
        'No new readings',
        'No readings for 46 minutes',
    ]);
    expect(look(web, [], fine, reading({ at: ago(3 * 3_600_000) }))[3]).toBe('No readings for 3 hours');
    expect(look(web, [], fine, reading({ at: ago(STALE_MS - 5_000) }))[0]).toBeNull();
    expect(look(web, [site('shop', { status: 'down' })], fine, old)[0]).toBe('down');
});

it('gives a list the state of the page', () => {
    const sites = [site('shop', { status: 'down' }), site('blog', { response_ms: 2000 })];
    const cases: Array<[string, SiteUnit[], boolean, string]> = [
        ['disk', sites, true, ago(0)],
        ['down', sites, false, ago(0)],
        ['look', sites.slice(1), false, ago(0)],
        ['look', [site('api', { deploy_failed: true })], false, ago(0)],
        ['stale', [site('api')], false, ago(STALE_MS + 60_000)],
        ['ready', [site('api')], false, ago(0)],
    ];
    for (const [state, own, almost_full, at] of cases) {
        const marks = { ...countSites(own), disk_almost_full: almost_full, measured_at: at };
        expect(listedOf({ status: 'ready', marks })).toBe(state);
        const page = serverAnswer(web, own, { used_percent: 40, almost_full }, reading({ at }));
        expect(page.trouble === null, state).toBe(state === 'ready');
    }
    expect(listedOf({ status: 'ready', unreachable: true })).toBe('unreachable');
    expect(listedOf({ status: 'failed' })).toBe('failed');
    expect(listedOf({ status: 'provisioning', marks: { ...countSites(sites), disk_almost_full: false } })).toBe(
        'provisioning',
    );
});

it('names the database program that does not answer, before a full disk and sites that are down', () => {
    const sites = [site('shop', { status: 'down' })];
    const full: DiskOutlook = { used_percent: 99, almost_full: true };
    const mysql = { kind: 'mysql', runs: false } as const;
    expect(look(web, sites, full, null, [mysql])).toEqual(['database', 'bad', 'MySQL stopped', 'MySQL does not run']);
    expect(look(web, [], fine, null, [{ ...mysql, runs: true }]).slice(2)).toEqual([
        'MySQL does not answer',
        'MySQL does not answer',
    ]);
    const both = [{ kind: 'postgresql', runs: false } as const, mysql];
    expect(look(web, [], fine, null, both)[3]).toBe('PostgreSQL and MySQL do not run');
    const marks = { ...countSites([]), disk_almost_full: true, stopped: ['mysql' as const] };
    expect(listedOf({ status: 'ready', marks })).toBe('database');
    expect(listedOf({ status: 'ready', unreachable: true, marks })).toBe('unreachable');
});
