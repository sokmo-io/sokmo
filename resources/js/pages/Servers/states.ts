import type { Tone } from '@/lib/status';
import { serverState, type ServerState } from '@/lib/troubles';
import type { ServerSummary } from '@/types/models';

/** Problems first. */
export const serverStates: Array<{ value: ServerState; label: string; tone: Tone; dot: string }> = [
    { value: 'unreachable', label: 'Unreachable', tone: 'bad', dot: 'bg-danger-fg' },
    { value: 'failed', label: 'Setup failed', tone: 'bad', dot: 'bg-danger-fg' },
    { value: 'alerts', label: 'Open alerts', tone: 'warn', dot: 'bg-attention-fg' },
    { value: 'provisioning', label: 'Setting up', tone: 'info', dot: 'bg-info-fg' },
    { value: 'waiting', label: 'Waiting', tone: 'neutral', dot: 'bg-fg-subtle' },
    { value: 'ready', label: 'Ready', tone: 'ok', dot: 'bg-success-fg' },
];

export type ServerFilter = ServerState | 'restart';

/** A link leads to the servers that wait for a restart; it is no choice of its own. */
export const serverFilters: Array<{ value: ServerFilter; label: string; tone: Tone; dot: string }> = [
    ...serverStates,
    { value: 'restart', label: 'Reboot needed', tone: 'warn', dot: 'bg-attention-fg' },
];

/** The state of `?status=`, or null for all servers. */
export const chosenState = (status: string) => serverFilters.find(({ value }) => value === status) ?? null;

export const inState = (servers: ServerSummary[], state: ServerFilter) =>
    servers.filter((server) => (state === 'restart' ? server.reboot_required : serverState(server) === state));
