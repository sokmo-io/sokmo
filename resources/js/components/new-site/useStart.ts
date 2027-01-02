import { useQueryParam } from '@/hooks/useQueryParam';
import { isReady, noAnswer } from '@/lib/newSite';
import type { PublicId } from '@/types/models';
import type { SiteCreatePageProps } from '@/types/pages';

/** What the page before this one said already: a server, a database server, an address or a project. */
export function useStart({ servers, closed_panel_server, database_servers: hosts = [] }: SiteCreatePageProps) {
    const project = useQueryParam('project');
    const wanted = useQueryParam('server') ?? '';
    // ⌘K's "Create a site for '…'" passes what was typed.
    const domain = (useQueryParam('domain') ?? '').trim().toLowerCase();
    const ready = servers.filter(isReady);
    const fromServer = ready.find((server) => server.id === wanted);
    // One that does not answer now is still the one that is wanted, so no other takes its place.
    const from = fromServer ?? servers.find((server) => server.id === wanted && server.unreachable);
    // "Add a database" on a server that keeps databases for others.
    const wantedHost = useQueryParam('database_server');
    const fromHost = hosts.find((host) => host.id === wantedHost);
    // Only a server of the same project can use it.
    const near = fromHost ? ready.filter((server) => server.project_id === fromHost.project_id) : ready;
    const closed = wanted === closed_panel_server;
    const open = !closed && !from && near.length === 1;
    const server_id: PublicId = fromServer?.id ?? (open ? near[0].id : '');

    function hostsFor(id: string) {
        const app = ready.find((s) => s.id === id);
        if (!app) return [];
        const own = (db: { id: string }) => db.id === app.database_server_id;
        return hosts.filter((db) => db.project_id === app.project_id).toSorted((a, b) => +own(b) - +own(a));
    }

    /** Where the database of a site on this server goes when nobody says. */
    function databaseOn(id: string) {
        const near = hostsFor(id);
        const chosen = near.find((host) => host.id === fromHost?.id);
        const remote = chosen !== undefined || ready.find((s) => s.id === id)?.role === 'app';
        return {
            database: remote ? ('server' as const) : ('local' as const),
            database_server_id: (remote && (chosen ? [chosen] : near).find(isReady)?.id) || null,
        };
    }
    return {
        project,
        domain,
        ready,
        noAnswer: ready.length ? undefined : noAnswer(servers),
        closed,
        /** The server that this was opened from, also while it does not answer. */
        from,
        fromServer,
        fromHost,
        server_id,
        hostsFor,
        databaseOn,
        cancel: from || fromHost ? `/servers/${(from ?? fromHost)!.id}` : '/sites',
    };
}

export type Start = ReturnType<typeof useStart>;
