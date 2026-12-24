import { expect, it } from 'vite-plus/test';

import type { SecurityCheck, SecurityFleetServer, SecurityReport, SecurityStanding } from '@/types/security';

import { lastDays, nameParts, sayFleet, saySecurity } from './security';

const at = '2026-12-24T08:00:00Z';
const now = new Date('2026-12-24T12:00:00').getTime();
const days = (count: number) => new Date(now - count * 86_400_000).toISOString();

const report = (states: SecurityStanding[], more: Partial<SecurityReport> = {}): SecurityReport => ({
    agent_needed: null,
    looked_at: at,
    watched_since: at,
    looking: false,
    failed_at: null,
    old: false,
    count: states.filter((state) => state === 'look').length,
    unread: states.filter((state) => state === 'not_read').length,
    detail: {
        checks: states.map((state) => ({ state }) as SecurityCheck),
        things: [],
        accepted: [],
        picture: {} as NonNullable<SecurityReport['detail']>['picture'],
    },
    ...more,
});
const say = (value: SecurityReport) => {
    const { tone, strong, rest } = saySecurity(value);
    return `${tone}: ${[strong, rest].filter(Boolean).join(' ')}`;
};

it('says in one sentence how the server is, and calls nothing fine that was not read', () => {
    expect(say(report(['fine', 'fine', 'does_not_apply']))).toBe('ok: All 2 checks are fine. Nothing to do.');
    expect(say(report(['look', 'fine']))).toBe('warn: 1 thing to look at. The other check is fine.');
    expect(say(report(['look', 'fine', 'accepted', 'not_read']))).toBe(
        'warn: 1 thing to look at. 1 check is fine. 1 is accepted. 1 check could not be read.',
    );
    expect(say(report(['fine', 'not_read']))).toBe('none: 1 check could not be read. 1 check is fine.');
    expect(say(report(['fine', 'accepted']))).toBe('ok: Nothing to do. 1 check is fine, and 1 is accepted.');
});

it('never says fine about an old look, no look or an old agent', () => {
    const fine: SecurityStanding[] = ['fine'];
    expect(say(report(fine, { old: true }))).toMatch(/^warn: The last look is too old/);
    expect(say(report([], { looked_at: null }))).toMatch(/^none: Not looked at yet/);
    expect(say(report([], { looked_at: null, looking: true }))).toMatch(/^none: Sokmo is looking/);
    expect(say(report([], { looked_at: null, agent_needed: '0.15.0' }))).toMatch(/^none: .*agent 0\.15\.0/);
});

it('tells a member that there is something, and not what or how many', () => {
    expect(say(report([], { detail: null, count: 3 }))).toBe(
        'warn: There is something to look at. Ask an owner or admin.',
    );
    expect(say(report([], { detail: null, unread: 1 }))).toBe('none: 1 check could not be read.');
    expect(say(report([], { detail: null }))).toBe('ok: Nothing to do.');
});

it('counts a server without an answer as not known', () => {
    const server = (more: Partial<SecurityFleetServer>) =>
        ({ looked_at: at, old: false, count: 0, unread: 0, ...more }) as SecurityFleetServer;
    const strong = (...servers: Array<Partial<SecurityFleetServer>>) => sayFleet(servers.map(server)).strong;
    expect(strong({})).toBe('The server is fine.');
    expect(strong({}, {})).toBe('All 2 servers are fine.');
    expect(strong({}, { looked_at: null })).toBe('1 server has no answer yet.');
    expect(strong({}, { old: true }, { unread: 1 })).toBe('2 servers have no answer yet.');
    expect(strong({ count: 2 }, { count: 1 })).toBe('3 things to look at.');
    expect(strong({ count: 2 }, {}, {}, {}, {})).toBe('1 of 5 servers have something to look at.');
});

it('colours only the days that somebody looked at', () => {
    const count = (states: string[]) =>
        ['unknown', 'before', 'since'].map((state) => states.filter((one) => one === state).length);
    expect(count(lastDays(days(2), days(30), false, now))).toEqual([0, 11, 3]);
    expect(count(lastDays(days(2), days(5), false, now))).toEqual([8, 3, 3]);
    expect(count(lastDays(days(0), days(0), true, now))).toEqual([13, 0, 1]);
    expect(count(lastDays(days(40), days(40), false, now))).toEqual([0, 0, 14]);
});

it('keeps the end of a long name', () => {
    for (const whole of ['fra-app-1', 'shop.eu-central.acme-logistics.example.com']) {
        expect(nameParts(whole)).toEqual([whole, '']);
    }
    for (const name of ['acme-logistics-eu-central-production-db1', 'averyveryverylongnamewithoutdashes']) {
        const [start, end] = nameParts(name);
        expect(start + end).toBe(name);
        expect(end.length).toBeLessThanOrEqual(10);
        expect(end.length).toBeGreaterThan(0);
    }
});
