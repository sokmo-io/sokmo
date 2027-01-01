import { describe, expect, it } from 'vite-plus/test';

import type { MapServer, OverviewSummary, OverviewTrouble, SiteStates } from '@/types/pages';
import { overviewLayout, overviewLine, overviewSentence, restWord, serverWord } from './overview';

const none: SiteStates = { down: 0, slow: 0, deploying: 0, unchecked: 0, waiting: 0, up: 0 };
const summary = (sites: Partial<SiteStates>, servers = {}, seconds: number | undefined = 20): OverviewSummary => ({
    sites: { ...none, ...sites },
    servers: { total: 20, waiting: 0, unreachable: 0, failed: 0, stopped: 0, ...servers },
    last_check_seconds: seconds,
});
const silent: OverviewTrouble = {
    kind: 'unreachable',
    server_id: 'w3',
    server_name: 'web-3',
    since: '2026-12-22T12:00:00Z',
    sites: 40,
    down: 0,
};
const inProject = (path: string) => `${path}${path.includes('?') ? '&' : '?'}project=p1`;

describe('the sentence', () => {
    it.each([
        ['6 of 400 sites are down', summary({ down: 6, up: 394 }), []],
        ['1 of 400 sites is down', summary({ down: 1, up: 399 }), []],
        ['All 3 sites are down', summary({ down: 3 }), []],
        ['No site is down, but web-3 does not answer', summary({ up: 400 }, { unreachable: 1 }), [silent]],
        ['No site is down, but 4 servers do not answer', summary({ up: 400 }, { unreachable: 4 }), [silent]],
        ['Everything is up', summary({ up: 390, slow: 10 }), []],
        ['No site is down', summary({ up: 390, deploying: 10 }), []],
        ['No site is deployed yet', summary({ waiting: 12 }), []],
        ['The checks stopped', summary({ down: 6, up: 394 }, {}, 301), []],
    ] as Array<[string, OverviewSummary, OverviewTrouble[]]>)('says "%s"', (sentence, sums, troubles) => {
        expect(overviewSentence(sums, troubles)).toBe(sentence);
    });

    it('names the site of a short list', () => {
        expect(overviewSentence(summary({ down: 1, up: 2 }), [], ['shop', 'blog', 'docs'])).toBe('shop is down');
        expect(overviewSentence(summary({ down: 1 }), [], ['shop'])).toBe('shop is down');
        expect(overviewSentence(summary({ waiting: 1 }), [], ['shop'])).toBe('shop waits for its first deploy');
    });
});

describe('a line of "Needs a look"', () => {
    const line = (trouble: OverviewTrouble) => overviewLine(trouble, inProject);
    const site = {
        kind: 'site',
        id: 's1',
        name: 'shop',
        server_name: 'web-1',
        problem: 'down',
        since: null,
        after_deploy: false,
        status_code: 500,
    } as const;

    it('counts the steps of the server that is set up', () => {
        const failed = { kind: 'setup_failed', server_id: 'w1', server_name: 'web-1', step: 1 } as const;
        expect(line(failed).detail).toBe('Step 2 of 8: Install packages');
        expect(line({ ...failed, runs_panel: true }).detail).toBe('Step 2 of 3: Install the agent');
    });

    it('says only what the last check proves', () => {
        expect(line(site)).toMatchObject({ title: 'shop is down', detail: 'It answers with error 500' });
        expect(line({ ...site, status_code: 0 }).detail).toBe('It does not answer');
        expect(line({ ...site, status_code: 302 }).detail).toBe('It answers with 302 instead of 200');
        expect(line({ ...site, status_code: null }).detail).toBe('On web-1');
        expect(line({ ...site, after_deploy: true }).title).toBe('shop went down after a deploy');
        expect(line({ ...site, problem: 'setup_failed' }).title).toBe('The setup of shop failed');
    });

    it('leads a line for several to the list with exactly those', () => {
        const names = ['a', 'b', 'c', 'd'];
        expect(line({ kind: 'after_deploy', sites: 6, names, since: null })).toMatchObject({
            title: '6 sites went down after a deploy',
            detail: 'a, b, c, d and 2 more',
            href: '/sites?status=after-deploy&project=p1',
            several: true,
        });
        expect(line({ kind: 'same_answer', status_code: 502, sites: 4, names, since: null })).toMatchObject({
            title: '4 sites answer with error 502',
            href: '/sites?status=answer-502&project=p1',
        });
        const onOne = { kind: 'sites', server_id: 'w1', server_name: 'web 1', since: null } as const;
        expect(line({ ...onOne, sites: 3, down: 3 })).toMatchObject({
            title: '3 sites on web 1 are down',
            href: '/sites?server=web%201&status=down&project=p1',
        });
        // Without a project the page of the server has them all.
        const team = overviewLine({ ...onOne, sites: 3, down: 3 }, (path) => path);
        expect(team.href).toBe('/servers/w1/sites?status=down');
        expect(line({ ...onOne, sites: 3, down: 2 })).toMatchObject({
            title: '3 sites on web 1 have a problem',
            detail: '2 down',
            href: '/sites?server=web%201&status=problem&project=p1',
        });
        expect(line({ kind: 'servers', problem: 'alerts', servers: 4, names })).toMatchObject({
            title: '4 servers have open alerts',
            href: '/servers?status=alerts&project=p1',
        });
    });

    it('says the level of an alert only while the measurement is fresh', () => {
        const alert = { kind: 'alerts', server_id: 'd1', server_name: 'db-1', alerts: ['Disk'] } as const;
        const disk = { cpu: 10, memory: 40, disk: 91, disk_bytes: [146e9, 160e9] as [number, number] };
        expect(line({ ...alert, alerts: ['Disk'], levels: disk }).title).toBe('The disk of db-1 is 91% full');
        expect(line({ ...alert, alerts: ['Disk'] })).toMatchObject({
            title: 'db-1 has an open alert',
            detail: 'Disk',
        });
    });

    it('does not call the sites of a silent server down', () => {
        expect(line(silent)).toMatchObject({
            title: 'web-3 does not answer',
            detail: 'Sokmo cannot connect to it, but none of its 40 sites is down',
        });
    });
});

describe('the words at the end of a server', () => {
    const server: MapServer = {
        id: 'w1',
        name: 'web-1',
        status: 'ready',
        states: { ...none, up: 12 },
        failing: 0,
        sites: [],
    };
    const word = (more: Partial<MapServer>) => serverWord({ ...server, ...more }, (path) => path);

    it('says the worst that is true', () => {
        expect(word({})).toEqual({ text: '12 up', href: `/servers/${server.id}/sites?status=up`, settled: true });
        expect(serverWord(server, inProject).href).toBe('/sites?server=web-1&status=up&project=p1');
        expect(word({ states: { ...none, down: 3, slow: 4, up: 5 } }).text).toBe('3 down');
        expect(word({ states: { ...none, waiting: 1, up: 5 }, failing: 1 }).text).toBe('1 problem');
        expect(word({ states: { ...none, slow: 4, up: 5 }, open_alerts: ['Disk'] }).text).toBe('1 alert');
        expect(word({ states: { ...none, deploying: 12 } }).text).toBe('12 deploying');
        expect(word({ unreachable_since: '2026-12-22T12:00:00Z' }).text).toBe('does not answer');
        expect(word({ states: none, role: 'database' })).toEqual({ text: 'databases', settled: true });
    });

    it('says what the servers without a line have', () => {
        const rest = { servers: 14, states: { ...none, up: 261 }, unsettled: false };
        expect(restWord(rest)).toBe('261 sites, all up');
        expect(restWord({ ...rest, states: { ...none, slow: 6, deploying: 3, waiting: 1 }, unsettled: true })).toBe(
            '6 slow, 3 deploying',
        );
        expect(restWord({ ...rest, unsettled: true })).toBe('some need a look');
    });
});

describe('overviewLayout', () => {
    const layout = (lines: number, sites: number, servers: number, measured: boolean, rest = false) => {
        const { columns, charts } = overviewLayout({ lines, sites, servers, measured, rest });
        return [columns, charts];
    };
    it('fills the room beside a list of sites with charts', () => {
        expect(layout(0, 1, 1, true)).toEqual([true, 0]);
        expect(layout(0, 6, 1, true)).toEqual([true, 1]);
        expect(layout(2, 10, 2, true)).toEqual([true, 2]);
    });
    it('gives a single server the room that no chart fills', () => {
        const roomy = (sites: number, servers = 1) =>
            overviewLayout({ lines: 0, sites, servers, measured: true, rest: false }).roomy;
        expect([1, 3, 4, 5].map((sites) => roomy(sites))).toEqual([false, false, true, false]);
        expect(roomy(4, 2)).toBe(false);
    });
    it('puts the servers below when they are much higher than what is beside them', () => {
        expect(layout(1, 0, 3, true)).toEqual([false, 0]);
        expect(layout(5, 0, 6, false, true)).toEqual([true, 0]);
    });
});

describe('a database that does not answer', () => {
    const line: OverviewTrouble = {
        kind: 'database',
        server_id: 'db',
        server_name: 'db-1',
        programs: ['mysql'],
        since: null,
        sites: 4,
        down: 0,
    };
    it('ends "everything is up"', () => {
        expect(overviewSentence(summary({ up: 4 }, { stopped: 1 }), [line])).toBe(
            'No site is down, but MySQL on db-1 does not answer',
        );
    });
    it('says how many sites use it', () => {
        const detail = (down: number) => overviewLine({ ...line, down }, (path) => path).detail;
        expect(detail(0)).toBe('4 sites use it. Pages that need data fail');
        expect(detail(1)).toBe('4 sites use it, and 1 of them is down');
        expect(detail(4)).toBe('4 sites use it, and all of them are down');
    });
});
