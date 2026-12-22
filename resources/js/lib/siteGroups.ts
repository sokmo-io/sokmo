import type { SiteRow } from '@/types/models';
import type { Project } from '@/types/shared';

import { groupRows, several, type Group, type Grouping } from './groups';

/** Up to this many sites are one flat list. */
const FLAT_TO = 10;
/** Up to this many, groups start open. */
const OPEN_TO = 50;

export const startsOpen = (sites: number) => sites <= OPEN_TO;

/** The ways to group these sites that give two groups or more, the usual one first. */
export function groupingsOf(sites: SiteRow[]): Grouping[] {
    if (sites.length <= FLAT_TO) return [];
    const ways: Grouping[] = [];
    if (several(sites, (site) => site.project_id)) ways.push('project');
    if (several(sites, (site) => site.server_id)) ways.push('server');
    return ways.length > 0 ? [...ways, 'none'] : [];
}

export function groupSites(sites: SiteRow[], by: Grouping, projects: Project[]): Group<SiteRow>[] {
    const names = new Map(projects.map((project) => [project.id, project.name]));
    return groupRows(sites, (site) =>
        by === 'project'
            ? [site.project_id, names.get(site.project_id) ?? 'Another project']
            : [site.server_id, site.server_name],
    );
}
