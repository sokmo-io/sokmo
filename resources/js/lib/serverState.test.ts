import { expect, it } from 'vite-plus/test';

import type { DiskOutlook, SiteUnit } from '@/types/models';

import { serverAnswer } from './serverState';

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
    expect(look(web, [site('shop')], fine, 41 * 86_400)).toEqual([
        null,
        'ok',
        'Works',
        'Works well, for 41 days without a restart',
    ]);
    expect(look(web, [site('shop', { status: 'waiting', response_ms: undefined })], fine, 60)[3]).toBe('Works well');
    // No reading yet.
    expect(look(web, [], null)[2]).toBe('Ready');
});
