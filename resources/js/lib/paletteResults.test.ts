import { expect, it, vi } from 'vite-plus/test';

import type { PaletteSite } from '@/types/shared';

import { paletteResults, searchable, type Command, type PerItem, type Recent } from './paletteResults';
import { vocabulary } from './paletteWords';

const run = () => {};
const page: Command = { id: 'go-/sites', group: 'Go to', label: 'Sites', run };
const invite: Command = { id: 'invite', group: 'Actions', label: 'Invite someone', typedOnly: true, run };
const site = (name: string, domain = 'example.com'): Command => ({
    id: `site-${name}`,
    group: 'Sites',
    label: name,
    site: { id: name, name, domain, runtime: 'rust' },
    run,
});
const recent = (id: string): Recent => ({ key: `site-${id}`, kind: 'site', label: id, href: `/sites/${id}` });
const fleet = { sites: 10, servers: 2, down: 1, deploying: 1, serversFailed: 1, serversUnreachable: 1 };

function search(list: Command[], query: string, options: Partial<Parameters<typeof paletteResults>[0]> = {}) {
    const sites = new Map<string, PaletteSite>();
    for (const { site } of list) if (site) sites.set(site.id, site);
    return paletteResults({
        commands: searchable(list, sites, new Map()),
        perItem: [],
        recents: [],
        manage: false,
        deploy: false,
        loaded: true,
        loading: false,
        fleet,
        visit: run,
        query,
        ...options,
    });
}

const ids = (result: ReturnType<typeof search>) => result.flat.map(({ id }) => id);
const shops = Array.from({ length: 52 }, (_, i) => site(`shop-${i}`));
const logs: PerItem = {
    key: 'site-logs',
    kind: 'site',
    group: 'Go to',
    label: 'Logs of',
    words: vocabulary('Logs of', 'error'),
    count: shops.length,
    row: (id) => ({ id: `logs-${id}`, group: 'Go to', label: `Logs of ${id}`, run }),
};

it('keeps the idle groups in order, hides typed-only rows and counts what was left out', () => {
    const actions = ['one', 'two', 'three', 'four'].map((id) => ({ ...invite, id, typedOnly: false }));
    const result = search(
        [
            ...actions,
            ...shops,
            page,
            invite,
            { ...page, id: 'look', group: 'Needs a look' },
            { ...page, id: 'recent', group: 'Recent' },
        ],
        '  ',
        { manage: true },
    );
    expect(result.sections.map(({ group, items, more }) => [group, items.length, more])).toEqual([
        ['Recent', 1, 0],
        ['Needs a look', 1, 0],
        ['Go to', 1, 0],
        ['Sites', 5, 47],
        ['Actions', 3, 1],
    ]);
    expect(ids(result).slice(-3)).toEqual(['one', 'two', 'three']);
});

it('keeps room for the counts while loading and waits for the index before suggesting anything', () => {
    const waiting = { loading: true, loaded: false };
    expect(search([], '', waiting).sections.map(({ group, coming, more }) => [group, coming, more])).toEqual([
        ['Needs a look', 4, 0],
        ['Sites', 5, 5],
        ['Servers', 2, 0],
    ]);
    expect(search([], 'missing', waiting).flat).toEqual([]);
    expect(search([], 'missing', { loaded: false }).flat).toEqual([]);
});

it('orders groups by their best match, keeps ties stable and omits repeated rows when typing', () => {
    const list: Command[] = [
        site('other', 'shop.example.com'),
        site('shop-z'),
        site('shop-b'),
        site('shóp'),
        { ...page, keywords: 'shop' },
        { ...page, label: 'Shop', group: 'Recent' },
        { ...page, label: 'Shop', group: 'Needs a look' },
    ];
    const result = search(list, '  OPEN Shop ');
    expect(ids(result)).toEqual(['site-shóp', 'site-shop-z', 'site-shop-b', 'site-other', 'go-/sites']);
    expect(result.hits.get('site-shóp')).toEqual(new Set([0, 1, 2, 3]));
    expect(ids(search(list, 'shop other'))).toEqual(['site-other']);
});

it('uses loose names only when there is neither a direct match nor help', () => {
    const loose = search([site('shop')], 'shp');
    expect(loose.hits.get('site-shop')).toEqual(new Set([0, 1, 3]));
    expect(ids(search([site('shop'), site('shp')], 'shp'))).toEqual(['site-shp']);
    const help = search([site('footpath')], 'ftp');
    expect(help.help[0]).toContain('Sokmo has no FTP');
    expect(help.flat[0]).toMatchObject({ group: 'Go to', label: 'Search the diary for “ftp”' });
});

it('shows five direct actions, then asks and offers the first three visits', () => {
    const few = shops.slice(0, 5);
    const firstFive = few.map(({ label }) => `logs-${label}`);
    expect(ids(search(few, 'logs', { perItem: [{ ...logs, count: 5 }] }))).toEqual(firstFive);
    const options = { perItem: [logs], recents: ['shop-9', 'shop-7', 'shop-1', 'shop-2'].map(recent) };
    expect(ids(search(shops, 'error', options))).toEqual([
        'asks-site-logs',
        'logs-shop-9',
        'logs-shop-7',
        'logs-shop-1',
    ]);
    expect(ids(search(shops, 'logs shop', options))).toEqual(firstFive);
    expect(ids(search(shops, 'shop-51', options))).toEqual(['site-shop-51', 'logs-shop-51']);
    const choices = search(shops, '', { ...options, asking: logs.key });
    expect(ids(choices).slice(0, 5)).toEqual([
        'ask-logs-shop-9',
        'ask-logs-shop-7',
        'ask-logs-shop-1',
        'ask-logs-shop-2',
        'ask-logs-shop-0',
    ]);
    for (const result of [choices, search(shops, 'shop')]) {
        expect(result.flat).toHaveLength(50);
        expect(result.sections[0].more).toBe(2);
    }
});

const server = (name: string): Command => ({ id: `server-${name}`, group: 'Servers', label: name, run });
const serverLogs: PerItem = {
    ...logs,
    key: 'server-server-logs',
    kind: 'server',
    count: 1,
    who: 'manage',
    row: (id) => ({ ...page, id: `server-logs-${id}`, label: `Logs of ${id}` }),
};

it('takes “server” as a name before a kind and skips servers without the requested page', () => {
    const servers = Array.from({ length: 7 }, (_, i) => server(`web-${i}`));
    const backups: PerItem = {
        key: 'server-backups',
        kind: 'server',
        group: 'Go to',
        label: 'Backups of',
        words: vocabulary('Backups of'),
        count: 6,
        row: (id) => (id === 'web-0' ? undefined : { ...page, id: `backups-${id}` }),
    };
    const options = { perItem: [backups] };
    expect(ids(search(servers, 'server backups', options))).toEqual(['asks-server-backups']);
    expect(ids(search([...servers, server('old-server')], 'server backups', options))).toEqual(['backups-old-server']);
    const asked = { ...options, asking: backups.key };
    expect(search(servers, 'web-0', asked).flat).toEqual([]);
    expect(ids(search(servers, 'web-3', asked))).toEqual(['ask-backups-web-3']);
});

it.each([
    [false, false, ['site-shop', 'logs-shop'], ['search-diary-for']],
    [false, true, ['site-shop', 'logs-shop', 'deploy-shop'], ['search-diary-for']],
    [true, true, ['site-shop', 'logs-shop', 'deploy-shop'], ['server-logs-web']],
] as const)('checks actions for manage %s and deploy %s', (manage, deploy, siteRows, serverRows) => {
    const deploySite: PerItem = {
        key: 'site-deploy',
        kind: 'site',
        group: 'Actions',
        label: 'Deploy',
        words: vocabulary('Deploy'),
        who: 'deploy',
        count: 1,
        row: (id) => ({ id: `deploy-${id}`, group: 'Actions', label: `Deploy ${id}`, run }),
    };
    const options = { manage, deploy };
    expect(ids(search([site('shop')], 'shop', { ...options, perItem: [{ ...logs, count: 1 }, deploySite] }))).toEqual(
        siteRows,
    );
    expect(ids(search([server('web')], 'logs', { ...options, perItem: [serverLogs] }))).toEqual(serverRows);
    expect(ids(search([invite], 'invite', options))).toEqual([manage ? 'invite' : 'search-diary-for']);
});

it.each([
    [true, ' NEW.example.com ', 'create-site-for', '/sites/create?domain=new.example.com'],
    [false, 'new.example.com', 'search-diary-for', '/audit?q=new.example.com'],
    [true, 'x & y', 'search-diary-for', '/audit?q=x%20%26%20y'],
] as const)('chooses a fallback for manage %s and “%s”', (manage, query, id, href) => {
    const visit = vi.fn();
    const result = search([], query, { manage, visit });
    expect(ids(result)).toEqual([id]);
    expect(visit).not.toHaveBeenCalled();
    result.flat[0].run();
    expect(visit).toHaveBeenCalledWith(href);
});
