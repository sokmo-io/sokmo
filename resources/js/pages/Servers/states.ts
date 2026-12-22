import { listedLooks, listedOf, type ListedState } from '@/lib/serverState';
import type { Tone } from '@/lib/status';
import { serverState } from '@/lib/troubles';
import type { ServerSummary } from '@/types/models';

export const dots: Record<Tone, string> = {
    ok: 'bg-success-fg',
    warn: 'bg-attention-fg',
    bad: 'bg-danger-fg',
    info: 'bg-info-fg',
    done: 'bg-done-fg',
    neutral: 'bg-fg-subtle',
};

export type ServerFilter = ListedState | 'restart';

/** A link leads to the servers that wait for a restart; it is no choice of its own. */
export const serverFilters: Array<{ value: ServerFilter; label: string; tone: Tone; dot: string }> = [
    ...listedLooks,
    { value: 'restart' as const, label: 'Needs a restart', tone: 'warn' as const },
].map((look) => ({ ...look, dot: dots[look.tone] }));

/** The state of `?status=`, or null for all servers. */
export const chosenState = (status: string) => serverFilters.find(({ value }) => value === status) ?? null;

function isIn(server: ServerSummary, state: ServerFilter): boolean {
    if (state === 'restart') return server.reboot_required === true;
    // A link promises all of them, also those with something worse.
    if (state === 'alerts') return serverState(server) === 'alerts';
    return listedOf(server) === state;
}

export const inState = <S extends ServerSummary>(servers: S[], state: ServerFilter): S[] =>
    servers.filter((server) => isIn(server, state));
