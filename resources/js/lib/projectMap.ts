import { siteTotal } from '@/hooks/useFleetCounts';
import type { ProjectLink, ProjectServer, ProjectShowPageProps, ProjectSite, Use } from '@/types/pages';
import type { MakingPair } from '@/types/making';
import type { PublicId } from '@/types/models';

import { stoppedOn } from './databasePrograms';
import { compareText, formatNumber, plural } from './format';

export interface MapApp {
    server: ProjectServer;
    link: ProjectLink;
    /** Sites of this server that keep their data on another database server. */
    elsewhere: Array<{ name: string; sites: number }>;
}

/** A database server and the app servers whose sites mostly use it. */
export interface MapGroup {
    keeper: ProjectServer;
    apps: MapApp[];
}

export interface ProjectPicture {
    groups: MapGroup[];
    /** Servers without a line: they keep the data of their own sites, or have nothing to keep. */
    alone: ProjectServer[];
}

/** The servers without the halves of a new pair, which has its own cards. One with sites stays, because they show here. */
export function settledOf(servers: ProjectServer[], making: MakingPair[]): ProjectServer[] {
    const halves = new Set(making.flatMap(({ app, database }) => [app.id, database.id]));
    return servers.filter(({ id, sites, databases }) => {
        return !halves.has(id) || sites > 0 || databases.some(({ count }) => count > 0);
    });
}

/** Which servers belong together. Its own servers come before the ones it shares. */
export function pictureOf(servers: ProjectServer[], links: ProjectLink[]): ProjectPicture {
    const byId = new Map(servers.map((server) => [server.id, server]));
    const apps = new Map<PublicId, MapApp & { keeper: ProjectServer }>();
    for (const link of links) {
        const [server, keeper] = [byId.get(link.server_id), byId.get(link.database_server_id)];
        if (!server || !keeper) continue;
        const known = apps.get(server.id);
        if (known) known.elsewhere.push({ name: keeper.name, sites: link.sites });
        else apps.set(server.id, { server, link, keeper, elsewhere: [] });
    }
    const groups = new Map<PublicId, MapGroup>();
    for (const { keeper, ...app } of apps.values()) {
        const group = groups.get(keeper.id) ?? { keeper, apps: [] };
        group.apps.push(app);
        groups.set(keeper.id, group);
    }
    const inGroup = new Set([...apps.keys(), ...groups.keys()]);
    const byName = (a: ProjectServer, b: ProjectServer) =>
        Number(!!a.project) - Number(!!b.project) || compareText(a.name, b.name);
    for (const group of groups.values()) group.apps.sort((a, b) => byName(a.server, b.server));
    return {
        groups: [...groups.values()].sort((a, b) => byName(a.keeper, b.keeper)),
        alone: servers.filter((server) => !inGroup.has(server.id)).sort(byName),
    };
}

/** The sites of a server, those whose data stands beside them first, so that each row meets its database. */
export function sitesOn(sites: ProjectSite[], server: PublicId, keeper: PublicId): ProjectSite[] {
    const away = (site: ProjectSite) => Number(site.database?.server_id !== keeper);
    return sites.filter((site) => site.server_id === server).sort((a, b) => away(a) - away(b));
}

export const percentOf = (use: Use | null): number | null => (use && use[1] > 0 ? (use[0] / use[1]) * 100 : null);

const ALMOST_FULL = 90;

const isAre = (count: number) => (count === 1 ? 'is' : 'are');

/** "All 4 sites that use it are down." Only what the panel knows. */
function affected(sites: number, down: number, what: 'use' | 'run on', it = 'it'): string {
    if (sites === 0) return '';
    const verb = sites === 1 ? (what === 'use' ? `uses ${it}` : `runs on ${it}`) : `${what} ${it}`;
    if (down === 0) return `${plural(sites, 'site')} ${verb}.`;
    if (down < sites) return `${plural(sites, 'site')} ${verb}, and ${formatNumber(down)} ${isAre(down)} down.`;
    return sites === 1
        ? `The site that ${verb} is down.`
        : `${sites === 2 ? 'Both' : `All ${formatNumber(sites)}`} sites that ${verb} are down.`;
}

export interface ServerTrouble {
    server: ProjectServer;
    title: string;
    detail: string;
}

/** The servers that do not answer or whose database program does not run, and how many sites that concerns. */
export function serverTroubles({ servers, links }: Pick<ProjectShowPageProps, 'servers' | 'links'>): ServerTrouble[] {
    return servers
        .filter((server) => server.unreachable_since || server.stopped.length > 0)
        .map((server) => {
            const uses = links.filter((link) => link.database_server_id === server.id);
            const sum = (of: 'sites' | 'down') => uses.reduce((total, link) => total + link[of], 0);
            if (!server.unreachable_since) {
                const [sites, down] = server.stopped_for ?? [0, 0];
                const it = server.stopped.length > 1 ? 'them' : 'it';
                return {
                    server,
                    title: stoppedOn(server.stopped, server.name),
                    detail: affected(sites, down, 'use', it),
                };
            }
            const facts = [
                affected(sum('sites'), sum('down'), 'use'),
                affected(server.sites, server.sites_down, 'run on'),
            ];
            if ((percentOf(server.memory) ?? 0) >= ALMOST_FULL) facts.push('Its memory was almost full.');
            if ((percentOf(server.storage) ?? 0) >= ALMOST_FULL) facts.push('Its storage was almost full.');
            return {
                server,
                title: `${server.name} does not answer`,
                detail: facts.filter(Boolean).join(' '),
            };
        });
}

const words = ['No', 'One', 'Two', 'Three', 'Four', 'Five', 'Six', 'Seven', 'Eight', 'Nine', 'Ten'];
const inWords = (count: number) => words[count] ?? formatNumber(count);

/** How the servers share the work, in one sentence. Only said when every line works. */
function shape({ groups, alone }: ProjectPicture, links: ProjectLink[], total: number): string {
    const apps = groups.reduce((sum, group) => sum + group.apps.length, 0);
    if (groups.length === 0) {
        const [first] = alone;
        if (alone.length > 1) return `${plural(total, 'site')} on ${plural(alone.length, 'server')}.`;
        const sites = total === 1 ? 'the site' : 'the sites';
        const data = total === 1 ? 'its data' : 'their data';
        const keeps = first?.databases.some(({ count }) => count > 0);
        return keeps ? `One server runs ${sites} and keeps ${data}.` : `One server runs ${sites}.`;
    }
    if (alone.length > 0) return `${plural(total, 'site')} on ${plural(apps + alone.length, 'server')}.`;
    const users = links.reduce((sum, link) => sum + link.sites, 0);
    const some = users < total ? `${formatNumber(users)} of ${plural(total, 'site')}` : plural(total, 'site');
    const keep = users === 1 ? 'keeps its data' : 'keep their data';
    if (groups.length > 1) return `${some} ${keep} on ${formatNumber(groups.length)} database servers.`;
    if (users < total) return `${some} ${keep} on ${groups[0].keeper.name}.`;
    if (apps > 1) return `${inWords(apps)} app servers keep their data on one database server.`;
    return total === 1
        ? 'The site runs on one server and keeps its data on the other.'
        : 'The sites run on one server and keep their data on the other.';
}

export interface Says {
    tone: 'ok' | 'info' | 'warn' | 'bad' | 'neutral';
    text: string;
    more?: string;
}

function noDatabase(app: ProjectServer | undefined, keeper?: string): Says {
    return {
        tone: 'neutral',
        text: `${app?.name} has no database yet.`,
        more: app?.new_sites === false ? undefined : `Create a site there and choose ${keeper}: Sokmo connects them.`,
    };
}

/** The first line of the page. "Everything works" needs every site up, every line working and no problem. */
export function saysOf(
    props: Pick<ProjectShowPageProps, 'counts' | 'servers' | 'links'>,
    picture: ProjectPicture,
    problems: { bad: number; all: number },
): Says {
    const { counts, servers, links } = props;
    const total = siteTotal(counts);
    const unchecked = counts.sites_unchecked ?? 0;
    const upWords =
        `${formatNumber(counts.sites_up)} of ${plural(total, 'site')} ${isAre(counts.sites_up)} up` +
        (unchecked > 0 ? `, ${formatNumber(unchecked)} ${isAre(unchecked)} not checked.` : '.');
    if (problems.all > 0) {
        const allUp = total > 0 && counts.sites_up === total;
        return {
            tone: problems.bad > 0 ? 'bad' : 'warn',
            text: total === 0 ? 'Something needs a look.' : allUp ? 'All sites are up.' : upWords,
        };
    }
    const setup = servers.filter(({ status }) => status === 'provisioning');
    if (setup.length > 0) {
        return {
            tone: 'info',
            text:
                setup.length === 1
                    ? `${setup[0].name} is being set up.`
                    : `${plural(setup.length, 'server')} are being set up.`,
        };
    }
    const unready = servers.find(({ status }) => status === 'waiting');
    if (unready) return { tone: 'neutral', text: `${unready.name} waits for its setup.` };
    const apart = links.find(({ state, sites }) => state === 'waiting' && sites === 0);
    const name = (id: PublicId) => servers.find((server) => server.id === id)?.name;
    if (apart?.can_connect) {
        const all = total === 1 ? 'The site is up. ' : total === 2 ? 'Both sites are up. ' : 'All sites are up. ';
        const sites = total === 0 ? '' : counts.sites_up === total ? all : `${upWords} `;
        return {
            tone: 'neutral',
            text: `${sites}${name(apart.server_id)} and ${name(apart.database_server_id)} are not connected yet.`,
        };
    }
    if (apart)
        return noDatabase(
            servers.find((server) => server.id === apart.server_id),
            name(apart.database_server_id),
        );
    const ready = links.find(({ state }) => state === 'ready');
    if (total === 0) {
        return {
            tone: 'neutral',
            text: ready
                ? `${name(ready.server_id)} and ${name(ready.database_server_id)} are connected. No sites yet.`
                : 'No sites yet.',
        };
    }
    if (counts.sites_deploying > 0) {
        const count = counts.sites_deploying;
        return { tone: 'info', text: `${plural(count, 'site')} ${isAre(count)} being deployed.` };
    }
    if (counts.sites_waiting > 0) {
        const count = counts.sites_waiting;
        return {
            tone: 'neutral',
            text: `${plural(count, 'site')} ${count === 1 ? 'waits' : 'wait'} for the first deploy.`,
        };
    }
    if (counts.sites_up < total || links.some(({ state }) => state !== 'works' && state !== 'ready')) {
        return { tone: 'neutral', text: upWords };
    }
    return { tone: 'ok', text: 'Everything works.', more: shape(picture, links, total) };
}
