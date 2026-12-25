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
        .replace(/^(\/servers\/[^/]+)\/(sites|databases|backups|access|updates|tuning|settings)$/, '$1')
        .replace(/^(\/sites\/[^/]+)\/(deployments|logs|environment|database|backups|queue|protection|settings)$/, '$1');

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

const KEY = 'sokmo:trail';

/** An address of this panel. What a tab saved is checked again: Back never leaves the panel. */
function isOurs(href: unknown): href is string {
    if (typeof href !== 'string' || !/^\/(?![/\\])/.test(href)) return false;
    try {
        return new URL(href, window.location.origin).origin === window.location.origin;
    } catch {
        return false;
    }
}

const isStop = (stop: Partial<TrailStop> | null): stop is TrailStop =>
    isOurs(stop?.href) && typeof stop.label === 'string' && stop.label !== '' && Number.isFinite(stop.scroll);

/** The trail that this tab had before a reload, when it belongs to the same person and team. */
export function savedTrail(workspace: string | null): Trail | null {
    if (typeof window === 'undefined' || !workspace) return null;
    try {
        const saved = JSON.parse(window.sessionStorage.getItem(KEY) ?? 'null') as Partial<Trail> | null;
        if (saved?.workspace !== workspace || !isOurs(saved.to) || !Array.isArray(saved.stops)) return null;
        return saved.stops.every(isStop) ? { to: saved.to, workspace, stops: saved.stops.slice(-LONGEST) } : null;
    } catch {
        return null;
    }
}

/** Keeps the trail for a reload of this tab, and nothing longer: it has the names of sites and servers. */
export function saveTrail(trail: Trail | null): void {
    try {
        if (trail?.workspace && trail.stops.length > 0) window.sessionStorage.setItem(KEY, JSON.stringify(trail));
        else window.sessionStorage.removeItem(KEY);
    } catch {
        // Then Back goes to the page above after a reload.
    }
}
