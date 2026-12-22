import type { OldFiles, ServerDetail, ServerReading, ServerUpdates } from '@/types/models';

interface Facts {
    server: Pick<ServerDetail, 'unreachable_since' | 'reboot_window' | 'postgres_restart_pending' | 'ssh_user'>;
    updates?: ServerUpdates | null;
    reading?: ServerReading | null;
}

export interface Restarts {
    /** Null when nobody knows. */
    server: boolean | null;
    /** The server does it itself at night. */
    byItself: boolean;
    /** Why PostgreSQL needs one. */
    postgres: 'settings' | 'files' | null;
    phpSites: OldFiles[];
    /** Rust and Go: a deploy does it too. */
    sites: OldFiles[];
    services: OldFiles[];
    /** All that a server with an older agent can say. */
    serviceCount: number;
}

const kinds = ['php_site', 'site', 'server', 'postgresql'];

/** What still uses files or settings from before a change, by who restarts it. */
export function restartsNeeded({ server, updates, reading }: Facts): Restarts {
    const files = server.unreachable_since ? [] : (updates?.old_files ?? []);
    const of = (kind: OldFiles['kind']) => files.filter((row) => row.kind === kind);
    const known = !server.unreachable_since && typeof reading?.reboot_required === 'boolean';
    // An older agent only counts them.
    const counted = !server.unreachable_since && (!updates || updates.reason === 'agent');
    return {
        server: known ? reading?.reboot_required === true : null,
        byItself: server.reboot_window === true,
        postgres: server.unreachable_since
            ? null
            : server.postgres_restart_pending
              ? 'settings'
              : of('postgresql').length > 0
                ? 'files'
                : null,
        phpSites: of('php_site'),
        sites: of('site'),
        // Also a kind that is new to this version.
        services: files.filter((row) => !kinds.includes(row.kind)),
        serviceCount: counted ? (reading?.services_need_restart ?? 0) : 0,
    };
}

export const partsNeedRestart = (restarts: Restarts) =>
    restarts.postgres !== null ||
    restarts.phpSites.length + restarts.sites.length + restarts.services.length + restarts.serviceCount > 0;

/** Things a person must do about updates. What the server installs or restarts by itself is not one. */
export function updatesToDo(facts: Facts): number {
    const { server, updates } = facts;
    if (server.unreachable_since) return 0;
    const restarts = restartsNeeded(facts);
    // An agent that Sokmo updates by itself, or a first look that comes, needs nobody.
    const unread =
        updates?.state === 'unknown' &&
        updates.reason !== 'silent' &&
        updates.reason !== 'no_answer' &&
        !(updates.reason === 'agent' && server.ssh_user === 'sokmo');
    return [restarts.server === true && !restarts.byItself, partsNeedRestart(restarts), unread].filter(Boolean).length;
}
