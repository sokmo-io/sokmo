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

/** The tabs of a server are one page, although each has an address. */
const pageOf = (path: string) => path.replace(/^(\/servers\/[^/]+)\/(sites|access|updates|settings)$/, '$1');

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
    const known = trail?.to === path && trail.workspace === workspace ? trail.stops : [];
    const visited = known.findIndex((stop) => pageOf(pathOf(stop.href)) === pageOf(to));
    if (isMenu(to)) return { to, workspace, stops: [] };
    if (visited >= 0) return { to, workspace, stops: known.slice(0, visited) };
    if (kindOf(pageOf(path)) === kindOf(pageOf(to)) && path !== to) return { to, workspace, stops: known };
    return { to, workspace, stops: [...known, from].slice(-LONGEST) };
}
