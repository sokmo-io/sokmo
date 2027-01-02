import { expect, it } from 'vite-plus/test';

import type { MakingPair } from '@/types/making';
import type { ProjectLink, ProjectServer } from '@/types/pages';

import { pictureOf, saysOf, serverTroubles, settledOf } from './projectMap';

const server = (id: string, role: ProjectServer['role'], more: Partial<ProjectServer> = {}): ProjectServer => ({
    id,
    name: id,
    role,
    status: 'ready',
    provider: 'custom',
    region: null,
    unreachable_since: null,
    reached_at: null,
    open_alerts: [],
    sites: 0,
    sites_down: 0,
    memory: null,
    storage: null,
    databases: [],
    stopped: [],
    ...more,
});
const link = (from: string, to: string, sites: number, more: Partial<ProjectLink> = {}): ProjectLink => ({
    server_id: from,
    database_server_id: to,
    state: 'works',
    network: 'private',
    sites,
    up: sites,
    down: 0,
    ...more,
});
const counts = {
    sites_up: 4,
    sites_down: 0,
    sites_deploying: 0,
    sites_waiting: 0,
    servers_total: 2,
    servers_waiting: 0,
    servers_failed: 0,
    servers_provisioning: 0,
    servers_unreachable: 0,
};
const fine = { bad: 0, all: 0 };

it('puts an app server under the database server that most of its sites use', () => {
    const servers = [server('app-1', 'app'), server('db-1', 'database'), server('db-2', 'database')];
    const { groups, alone } = pictureOf(servers, [link('app-1', 'db-2', 3), link('app-1', 'db-1', 1)]);
    expect(groups.map(({ keeper, apps }) => [keeper.name, apps.map((app) => app.elsewhere)])).toEqual([
        ['db-2', [[{ name: 'db-1', sites: 1 }]]],
    ]);
    expect(alone.map(({ name }) => name)).toEqual(['db-1']);
});

it('leaves a new pair to its own cards, and keeps a server that has something already', () => {
    const making = [{ app: { id: 'app-2' }, database: { id: 'db-1' } }] as MakingPair[];
    const names = (more: Partial<ProjectServer>) =>
        settledOf(
            [
                server('app-1', 'app', { sites: 2 }),
                server('app-2', 'app', { status: 'waiting' }),
                server('db-1', 'database', more),
            ],
            making,
        ).map(({ name }) => name);
    expect(names({ status: 'waiting' })).toEqual(['app-1']);
    const databases = [{ kind: 'postgresql' as const, version: '18', count: 1, bytes: null }];
    expect(names({ databases })).toEqual(['app-1', 'db-1']);
});

it('says how many sites a database server that does not answer takes down', () => {
    const servers = [server('app-1', 'app'), server('db-1', 'database', { unreachable_since: '2026-01-01T00:00:00Z' })];
    const says = (sites: number, down: number) =>
        serverTroubles({ servers, links: [link('app-1', 'db-1', sites, { down })] })[0].detail;
    expect(says(4, 4)).toBe('All 4 sites that use it are down.');
    expect(says(2, 2)).toBe('Both sites that use it are down.');
    expect(says(1, 1)).toBe('The site that uses it is down.');
    expect(says(4, 1)).toBe('4 sites use it, and 1 is down.');
    expect(says(4, 0)).toBe('4 sites use it.');
});

it('only says that everything works when every line is known to work', () => {
    const servers = [server('app-1', 'app', { sites: 4 }), server('db-1', 'database')];
    const says = (links: ProjectLink[]) => saysOf({ counts, servers, links }, pictureOf(servers, links), fine).text;
    expect(says([link('app-1', 'db-1', 4)])).toBe('Everything works.');
    const some = [link('app-1', 'db-1', 3)];
    expect(saysOf({ counts, servers, links: some }, pictureOf(servers, some), fine).more).toBe(
        '3 of 4 sites keep their data on db-1.',
    );
    expect(says([link('app-1', 'db-1', 4, { state: 'unknown' })])).toBe('4 of 4 sites are up.');
    expect(says([link('app-1', 'db-1', 0, { state: 'waiting' })])).toBe('app-1 has no database yet.');
});

it('counts only the sites whose database program does not answer', () => {
    const says = (more: Partial<ProjectServer>) => {
        const servers = [server('app-1', 'app', { sites: 4 }), server('db-1', 'database', more)];
        const [{ title, detail }] = serverTroubles({ servers, links: [link('app-1', 'db-1', 4)] });
        return `${title}. ${detail}`;
    };
    expect(says({ stopped: ['mysql'], stopped_for: [3, 1] })).toBe(
        'MySQL on db-1 does not answer. 3 sites use it, and 1 is down.',
    );
    expect(says({ stopped: ['postgresql', 'mysql'], stopped_for: [4, 0] })).toBe(
        'PostgreSQL and MySQL on db-1 do not answer. 4 sites use them.',
    );
});

it('does not suggest creating a site on a closed server to connect a pair', () => {
    const servers = [server('panel', 'app', { new_sites: false }), server('db', 'database')];
    const links = [link('panel', 'db', 0, { state: 'waiting' })];
    expect(saysOf({ counts, servers, links }, pictureOf(servers, links), fine).more).toBeUndefined();
});
