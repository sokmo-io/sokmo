import { compareText } from '@/lib/format';
import type { PublicId, ServerMarks, ServerStatus, ServerSummary } from '@/types/models';
import type { FailingSite, ServerProblem } from '@/types/pages';

import { groupRows } from './groups';

/** What to say about a server above a list. The sites that are down have lines of their own there. */
export function serverState(
    server: Pick<ServerSummary, 'status' | 'open_alerts'> & {
        unreachable_since?: string | null;
        marks?: Partial<ServerMarks>;
    },
): ProblemState | ServerStatus {
    if (server.unreachable_since) return 'unreachable';
    if (server.status !== 'ready') return server.status;
    if (server.marks?.stopped?.length) return 'database';
    return server.open_alerts?.length ? 'alerts' : 'ready';
}

export const failing = (site: Pick<FailingSite, 'status' | 'setup_failed' | 'removal_error'>) =>
    site.status === 'down' || Boolean(site.setup_failed) || Boolean(site.removal_error);

type ProblemState = 'unreachable' | 'failed' | 'database' | 'alerts';

export type Trouble =
    | { kind: 'servers'; state: ProblemState; servers: ServerProblem[] }
    | { kind: 'server'; state: ProblemState; server: ServerProblem }
    | { kind: 'sites'; server_id: PublicId; server_name: string; sites: number; down: number }
    | { kind: 'site'; site: FailingSite };

/** More servers with the same problem than this are one line. An open alert can wait, so two are enough. */
const SERVERS_TO: Record<ProblemState, number> = { unreachable: 3, failed: 3, database: 3, alerts: 1 };
/** From this many failing sites on one server, the server is the line. */
const FOLD_FROM = 3;

/**
 * What is wrong, one line for each cause: servers, then servers with several failing sites, then sites, and
 * open alerts last. `fold` is false where no list shows exactly these servers.
 */
export function troubles(sites: FailingSite[], servers: ServerProblem[], fold = true): Trouble[] {
    const linesOf = (state: ProblemState): Trouble[] => {
        const here = servers.filter((server) => serverState(server) === state);
        return fold && here.length > SERVERS_TO[state]
            ? [{ kind: 'servers', state, servers: here }]
            : here.map((server) => ({ kind: 'server', state, server }));
    };
    const silent = new Set(servers.filter((server) => server.unreachable_since).map((server) => server.id));
    const lines = [...linesOf('unreachable'), ...linesOf('failed'), ...linesOf('database')];
    const alone: FailingSite[] = [];
    for (const group of groupRows(sites.filter(failing), (site) => [site.server_id, site.server_name])) {
        if (silent.has(group.id)) continue;
        if (group.items.length < FOLD_FROM) {
            alone.push(...group.items);
            continue;
        }
        lines.push({
            kind: 'sites',
            server_id: group.id,
            server_name: group.name,
            sites: group.items.length,
            down: group.items.filter((site) => site.status === 'down').length,
        });
    }
    // The link after the last line leads to the sites that are down, so the others come first.
    alone.sort((a, b) => Number(a.status === 'down') - Number(b.status === 'down') || compareText(a.name, b.name));
    return [...lines, ...alone.map((site): Trouble => ({ kind: 'site', site })), ...linesOf('alerts')];
}
