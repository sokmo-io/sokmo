export interface TrailStop {
    href: string;
    label: string;
    scroll: number;
}

/** The pages that led to `to`, oldest first. The last one is where Back goes. */
export interface Trail {
    to: string;
    workspace: string | null;
    stops: TrailStop[];
}

const LONGEST = 20;
const pathOf = (href: string) => href.split(/[?#]/)[0];
/** `/sites/<id>` for every site, so a switch from one site to another is a step aside, not a step in. */
const kindOf = (path: string) => path.replace(/\/(\d+|[0-9a-f]{8}-[0-9a-f-]{27})(?=\/|$)/g, '/*');

/** The tabs of a server or a site are one page, although each has an address. */
export const pageOf = (path: string) =>
    path
        .replace(/^(\/servers\/[^/]+)\/(sites|access|updates|settings)$/, '$1')
        .replace(/^(\/sites\/[^/]+)\/(deployments|logs|environment|database|backups|queue|settings)$/, '$1');

const isDeploy = (path: string) => /^\/deployments\/./.test(path);
const isSite = (path: string) => kindOf(pageOf(path)) === '/sites/*';

/** The trail after a visit from the page `from` to the address `to`. */
export function follow(
    trail: Trail | null,
    from: TrailStop,
    to: string,
    workspace: string | null,
    /** A page of the main menu starts a new trail. */
    isMenu: (path: string) => boolean,
): Trail {
    const path = pathOf(from.href);
    const known = trail && pageOf(trail.to) === pageOf(path) && trail.workspace === workspace ? trail.stops : [];
    const visited = known.findIndex((stop) => pageOf(pathOf(stop.href)) === pageOf(to));
    if (isMenu(to)) return { to, workspace, stops: [] };
    if (visited >= 0) return { to, workspace, stops: known.slice(0, visited) };
    // A site is above its deploys: from there, Back does not go down again, nor to the site that was left.
    if (isDeploy(path) && isSite(to)) {
        return { to, workspace, stops: known.slice(0, known.findLastIndex((stop) => !isSite(pathOf(stop.href))) + 1) };
    }
    if (kindOf(pageOf(path)) === kindOf(pageOf(to)) && path !== to) return { to, workspace, stops: known };
    return { to, workspace, stops: [...known, from].slice(-LONGEST) };
}
