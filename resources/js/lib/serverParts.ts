import type { ServerShowPageProps, ServerTab } from '@/types/pages';

import type { IconName } from './status';

/** A number beside a part of a place. Only for what somebody has to look at. */
export interface PartCount {
    value: number;
    tone: 'warn' | 'bad';
    /** Read after the number, such as "down". */
    words: string;
}

export interface ServerPart {
    tab: ServerTab;
    label: string;
    icon: IconName;
    href: string;
    count?: PartCount;
}

/** Up to this many sites are rows on the overview. More are cells there, and have a part of their own. */
export const FEW_SITES = 5;

export const tabHref = (id: string, tab: ServerTab) => `/servers/${id}${tab === 'overview' ? '' : `/${tab}`}`;

const names: Record<ServerTab, [label: string, icon: IconName]> = {
    overview: ['Overview', 'overview'],
    sites: ['Sites', 'site'],
    access: ['Access', 'ssh-key'],
    updates: ['Updates', 'refresh'],
    settings: ['Settings', 'settings'],
};

export const partLabel = (tab: ServerTab) => names[tab][0];

type Facts = Pick<ServerShowPageProps, 'server' | 'sites' | 'tab' | 'updates' | 'panel_ip_missing'>;

/** The parts of a server's page, settings last. Each has an address of its own. */
export function serverParts({ server, sites, tab, updates, panel_ip_missing }: Facts): ServerPart[] {
    const counts: Partial<Record<ServerTab, PartCount>> = {
        sites: { value: sites.filter((site) => site.status === 'down').length, tone: 'bad', words: 'down' },
        access: {
            value: [server.agent_error, server.agent_update_error, panel_ip_missing].filter(Boolean).length,
            tone: 'warn',
            words: 'to look at',
        },
        updates: {
            value: updates?.waiting.filter((update) => update.kind !== 'other').length ?? 0,
            tone: 'warn',
            words: 'waiting',
        },
    };
    return (['overview', 'sites', 'access', 'updates', 'settings'] as const)
        .filter((part) => part !== 'sites' || sites.length > FEW_SITES || tab === 'sites')
        .map((part) => ({
            tab: part,
            label: names[part][0],
            icon: names[part][1],
            href: tabHref(server.id, part),
            count: counts[part]?.value ? counts[part] : undefined,
        }));
}
