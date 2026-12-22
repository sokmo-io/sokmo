import { usePage } from '@inertiajs/react';
import { useMemo } from 'react';

import type { Tone } from '@/lib/status';
import type { FleetCountsProp, PublicId } from '@/types/models';
import type { FleetOverall } from '@/types/shared';

export interface FleetSite {
    id: PublicId;
    name: string;
    domain: string;
    status?: string;
}

export interface FleetCounts {
    /** False when nothing on this page or in the palette lists the sites. */
    known: boolean;
    sites: number;
    up: number;
    down: number;
    deploying: number;
    waiting: number;
    serversFailed: number;
    serversSettingUp: number;
    serversWaiting: number;
    /** How many servers the page or palette lists; null when nothing does. */
    servers: number | null;
    downSites: FleetSite[];
    deployingSites: FleetSite[];
    overall: FleetOverall;
    /** The worst of the backend's `fleet.overall` and what the counts say. */
    tone: Tone;
}

interface SiteLike {
    id?: unknown;
    name?: unknown;
    domain?: unknown;
    status?: unknown;
}
interface ServerLike {
    status?: unknown;
    sites?: unknown;
}

function asSites(list: unknown): FleetSite[] {
    return Array.isArray(list)
        ? (list as SiteLike[])
              .filter((site) => typeof site?.id === 'string' && typeof site.domain === 'string')
              .map((site) => ({
                  id: site.id as PublicId,
                  name: typeof site.name === 'string' ? site.name : (site.domain as string),
                  domain: site.domain as string,
                  status: typeof site.status === 'string' ? site.status : undefined,
              }))
        : [];
}

const overallTone: Record<FleetOverall, Tone> = { ok: 'ok', deploying: 'info', failing: 'bad', recovered: 'warn' };
const rank: Record<Tone, number> = { bad: 0, warn: 1, info: 2, done: 3, neutral: 4, ok: 5 };

/** The worse of two tones: bad beats warn beats info beats done beats ok. */
export function worseTone(a: Tone, b: Tone): Tone {
    return rank[a] <= rank[b] ? a : b;
}

/**
 * The frame always uses the whole team. A filtered overview gets its own counts and status.
 */
export function useFleetCounts(scope: 'team' | 'overview' = 'team'): FleetCounts {
    const page = usePage();
    const props = page.props as Record<string, unknown> & {
        palette?: { sites?: unknown; servers?: unknown } | null;
        fleet?: { overall?: FleetOverall; counts?: FleetCountsProp | null };
        counts?: FleetCountsProp | null;
        project_overall?: FleetOverall | null;
        project?: unknown;
    };

    return useMemo(() => {
        let sites: FleetSite[] | null = null;
        let servers: ServerLike[] | null = null;
        const team = scope === 'team' && !!props.project;
        if (team) {
            sites = asSites(props.palette?.sites);
            servers = (props.palette?.servers as ServerLike[] | undefined) ?? null;
        } else if (page.component === 'Overview' && Array.isArray(props.servers)) {
            servers = props.servers as ServerLike[];
            sites = servers.flatMap((server) => asSites(server.sites));
        } else if (page.component === 'Sites/Index' && Array.isArray(props.sites)) {
            sites = asSites(props.sites);
        } else if (page.component === 'Servers/Index' && Array.isArray(props.servers)) {
            servers = props.servers as ServerLike[];
            sites = servers.flatMap((server) => asSites(server.sites));
        }
        if (!sites && Array.isArray(props.palette?.sites)) {
            sites = asSites(props.palette.sites);
        }
        if (!servers && Array.isArray(props.palette?.servers)) {
            servers = props.palette.servers as ServerLike[];
        }
        const list = sites ?? [];
        const serverList = servers ?? [];
        const downSites = list.filter((site) => site.status === 'down');
        const deployingSites = list.filter((site) => site.status === 'deploying');
        // The backend's counts win when sent: `fleet.overall` is derived from them, so both agree.
        const sent = (team ? null : props.counts) ?? props.fleet?.counts ?? null;
        const down = sent ? sent.sites_down : downSites.length;
        const deploying = sent ? sent.sites_deploying : deployingSites.length;
        const serversFailed = sent ? sent.servers_failed : serverList.filter((s) => s.status === 'failed').length;
        const serversSettingUp = sent
            ? sent.servers_provisioning
            : serverList.filter((s) => s.status === 'provisioning').length;
        const up = sent ? sent.sites_up : list.filter((site) => site.status === 'up').length;
        const waiting = sent ? sent.sites_waiting : list.filter((site) => site.status === 'waiting').length;
        const overall: FleetOverall =
            (scope === 'overview' ? props.project_overall : null) ?? props.fleet?.overall ?? 'ok';
        const derived: Tone = down > 0 || serversFailed > 0 ? 'bad' : deploying > 0 ? 'info' : 'ok';
        return {
            known: sent !== null || sites !== null,
            sites: sent ? up + down + deploying + waiting : list.length,
            up,
            down,
            deploying,
            waiting,
            serversFailed,
            serversSettingUp,
            serversWaiting: serverList.filter((s) => s.status === 'waiting').length,
            servers: servers ? serverList.length : null,
            downSites,
            deployingSites,
            overall,
            tone: worseTone(overallTone[overall] ?? 'ok', derived),
        };
    }, [
        scope,
        props.project,
        props.project_overall,
        page.component,
        props.servers,
        props.sites,
        props.palette,
        props.fleet,
        props.counts,
    ]);
}
