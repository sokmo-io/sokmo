import { compareText } from '@/lib/format';
import type { PublicId, SiteRow } from '@/types/models';
import type { UnreachableServer } from '@/types/pages';
import type { Project } from '@/types/shared';

export type Grouping = 'project' | 'server' | 'none';

/** Up to this many sites are one flat list. */
const FLAT_TO = 10;
/** Up to this many, groups start open. */
const OPEN_TO = 50;

export interface SiteGroup {
    id: PublicId;
    name: string;
    sites: SiteRow[];
}

export const startsOpen = (sites: number) => sites <= OPEN_TO;

/** The ways to group these sites that give two groups or more, the usual one first. */
export function groupingsOf(sites: SiteRow[]): Grouping[] {
    if (sites.length <= FLAT_TO) return [];
    const several = (of: (site: SiteRow) => PublicId) => sites.some((site) => of(site) !== of(sites[0]));
    const ways: Grouping[] = [];
    if (several((site) => site.project_id)) ways.push('project');
    if (several((site) => site.server_id)) ways.push('server');
    return ways.length > 0 ? [...ways, 'none'] : [];
}

/** The groups by name, so that none moves when a site goes down. Their sites keep the order they came in. */
export function groupSites(sites: SiteRow[], by: Grouping, projects: Project[]): SiteGroup[] {
    const names = new Map(projects.map((project) => [project.id, project.name]));
    const groups = new Map<PublicId, SiteGroup>();
    for (const site of sites) {
        const [id, name] =
            by === 'project'
                ? [site.project_id, names.get(site.project_id) ?? 'Another project']
                : [site.server_id, site.server_name];
        const group = groups.get(id) ?? { id, name, sites: [] };
        group.sites.push(site);
        groups.set(id, group);
    }
    return [...groups.values()].sort((a, b) => compareText(a.name, b.name));
}

export type Trouble =
    | { kind: 'servers'; servers: number; sites: number }
    | { kind: 'server'; server: UnreachableServer; sites: number }
    | { kind: 'sites'; server_id: PublicId; server_name: string; sites: number; down: number }
    | { kind: 'site'; site: SiteRow };

/** From this many failing sites on one server, the server is the line. */
const FOLD_FROM = 3;

const failing = (site: SiteRow) => site.status === 'down' || site.setup_failed || Boolean(site.removal_error);

/** What is wrong, one line for each cause: servers that do not answer, servers with several failing sites, sites. */
export function troubles(sites: SiteRow[], unreachable: UnreachableServer[]): Trouble[] {
    const byServer = groupSites(sites, 'server', []);
    const silent = unreachable.flatMap((server): Array<Trouble & { kind: 'server' }> => {
        const here = byServer.find((group) => group.id === server.id);
        return here ? [{ kind: 'server', server, sites: here.sites.length }] : [];
    });
    const lines: Trouble[] =
        silent.length > FOLD_FROM
            ? [{ kind: 'servers', servers: silent.length, sites: silent.reduce((sum, line) => sum + line.sites, 0) }]
            : [...silent];
    const alone: SiteRow[] = [];
    for (const group of byServer) {
        if (silent.some((line) => line.server.id === group.id)) continue;
        const bad = group.sites.filter(failing);
        if (bad.length < FOLD_FROM) {
            alone.push(...bad);
            continue;
        }
        lines.push({
            kind: 'sites',
            server_id: group.id,
            server_name: group.name,
            sites: bad.length,
            down: bad.filter((site) => site.status === 'down').length,
        });
    }
    // The link after the last line leads to the sites that are down, so the others come first.
    alone.sort((a, b) => Number(a.status === 'down') - Number(b.status === 'down') || compareText(a.name, b.name));
    return [...lines, ...alone.map((site): Trouble => ({ kind: 'site', site }))];
}
