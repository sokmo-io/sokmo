import { usePage } from '@inertiajs/react';
import { useMemo } from 'react';

import type { Tone } from '@/lib/status';
import type { FleetCountsProp } from '@/types/models';
import type { FleetOverall } from '@/types/shared';

export interface FleetCounts {
    /** False when the page came without counts. */
    known: boolean;
    sites: number;
    up: number;
    down: number;
    deploying: number;
    waiting: number;
    serversFailed: number;
    serversSettingUp: number;
    serversWaiting: number;
    serversUnreachable: number;
    servers: number | null;
    overall: FleetOverall;
    /** The worst of the backend's `fleet.overall` and what the counts say. */
    tone: Tone;
}

const overallTone: Record<FleetOverall, Tone> = {
    ok: 'ok',
    deploying: 'info',
    failing: 'bad',
    recovered: 'warn',
    unchecked: 'neutral',
};
const rank: Record<Tone, number> = { bad: 0, warn: 1, info: 2, done: 3, neutral: 4, ok: 5 };

/** Every site has one of these states. */
export const siteTotal = (counts: FleetCountsProp) =>
    counts.sites_up + counts.sites_down + counts.sites_deploying + counts.sites_waiting + (counts.sites_unchecked ?? 0);

/** The worse of two tones: bad beats warn beats info beats done beats ok. */
export function worseTone(a: Tone, b: Tone): Tone {
    return rank[a] <= rank[b] ? a : b;
}

/** The counts of the whole team. */
export function useFleetCounts(): FleetCounts {
    const { fleet } = usePage().props as {
        fleet?: { overall?: FleetOverall; counts?: FleetCountsProp | null };
    };
    const sent = fleet?.counts ?? null;
    const overall = fleet?.overall ?? 'ok';

    return useMemo(() => {
        const [up, down] = [sent?.sites_up ?? 0, sent?.sites_down ?? 0];
        const [deploying, waiting] = [sent?.sites_deploying ?? 0, sent?.sites_waiting ?? 0];
        const serversFailed = sent?.servers_failed ?? 0;
        const derived: Tone = down > 0 || serversFailed > 0 ? 'bad' : deploying > 0 ? 'info' : 'ok';
        return {
            known: sent !== null,
            sites: sent ? siteTotal(sent) : 0,
            up,
            down,
            deploying,
            waiting,
            serversFailed,
            serversSettingUp: sent?.servers_provisioning ?? 0,
            serversWaiting: sent?.servers_waiting ?? 0,
            serversUnreachable: sent?.servers_unreachable ?? 0,
            servers: sent?.servers_total ?? null,
            overall,
            tone: worseTone(overallTone[overall] ?? 'ok', derived),
        };
    }, [sent, overall]);
}
