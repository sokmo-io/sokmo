import type { DatabaseKind, OldFiles, ServerDetail, ServerReading, ServerUpdates } from '@/types/models';

interface Facts {
    server: Pick<
        ServerDetail,
        'unreachable_since' | 'reboot_window' | 'postgres_restart_pending' | 'programs' | 'ssh_user'
    >;
    updates?: ServerUpdates | null;
    reading?: ServerReading | null;
}

export interface Restarts {
    /** Null when nobody knows. */
    server: boolean | null;
    /** The server does it itself at night. */
    byItself: boolean;
    /** The database programs that need one, and what for. */
    databases: Array<
        | { kind: DatabaseKind; why: 'settings' | 'files' }
        /** It does not listen where sites on other servers need it. */
        | { kind: DatabaseKind; why: 'address'; addresses: string[] }
    >;
    phpSites: OldFiles[];
    /** Rust and Go: a deploy does it too. */
    sites: OldFiles[];
    services: OldFiles[];
    /** Databases that Sokmo does not manage. Only somebody who knows their apps restarts them. */
    foreign: OldFiles[];
    /** All that a server with an older agent can say. */
    serviceCount: number;
}

const kinds = ['php_site', 'site', 'server', 'postgresql', 'mysql'];

/** What still uses files or settings from before a change, by who restarts it. */
export function restartsNeeded({ server, updates, reading }: Facts): Restarts {
    const files = server.unreachable_since ? [] : (updates?.old_files ?? []);
    const of = (kind: OldFiles['kind']) => files.filter((row) => row.kind === kind);
    const known = !server.unreachable_since && typeof reading?.reboot_required === 'boolean';
    const second = server.programs?.find((program) => program.kind !== 'postgresql' && program.state === 'ready');
    const database = (kind: DatabaseKind, settings: boolean, old: OldFiles[]): Restarts['databases'] => {
        const addresses = server.programs?.find((program) => program.kind === kind)?.unreachable_on ?? [];
        if (addresses.length > 0) return [{ kind, why: 'address', addresses }];
        return settings ? [{ kind, why: 'settings' }] : old.length > 0 ? [{ kind, why: 'files' }] : [];
    };
    const isOurs = (row: OldFiles) => server.programs?.some((program) => row.name.startsWith(program.kind)) === true;
    // An older agent only counts them.
    const counted = !server.unreachable_since && (!updates || updates.reason === 'agent');
    return {
        server: known ? reading?.reboot_required === true : null,
        byItself: server.reboot_window === true,
        databases: server.unreachable_since
            ? []
            : [
                  ...database('postgresql', server.postgres_restart_pending, of('postgresql')),
                  ...(second ? database(second.kind, second.restart_pending === true, of('mysql').filter(isOurs)) : []),
              ],
        phpSites: of('php_site'),
        sites: of('site'),
        // Also a kind that is new to this version.
        services: files.filter((row) => !kinds.includes(row.kind)),
        foreign: of('mysql').filter((row) => !isOurs(row)),
        serviceCount: counted ? (reading?.services_need_restart ?? 0) : 0,
    };
}

export const partsNeedRestart = (restarts: Restarts) =>
    restarts.databases.length > 0 ||
    restarts.phpSites.length +
        restarts.sites.length +
        restarts.services.length +
        restarts.foreign.length +
        restarts.serviceCount >
        0;

/** Whether something still runs the version from before an update. New settings are not one. */
export const partsAreOld = (restarts: Restarts) =>
    partsNeedRestart({ ...restarts, databases: restarts.databases.filter(({ why }) => why === 'files') });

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
    const byHand = updates?.waiting.some((update) => update.fix && update.installer === 'person');
    // A source that cannot be read is one of `unread`.
    const keyEnds = updates?.sources.some((source) => source.current && source.key_ends_at);
    return [
        restarts.server === true && !restarts.byItself,
        partsNeedRestart(restarts),
        unread || keyEnds,
        byHand,
    ].filter(Boolean).length;
}
