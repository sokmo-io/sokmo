import type { ServerShowPageProps, ServerTab } from '@/types/pages';

import type { PartCount, PlacePart } from './placeParts';
import { updatesToDo } from './serverRestarts';
import type { IconName } from './status';

/** Up to this many sites are rows on the overview. More are cells there, and have a part of their own. */
export const FEW_SITES = 5;

export const tabHref = (id: string, tab: ServerTab) => `/servers/${id}${tab === 'overview' ? '' : `/${tab}`}`;

const names: Record<ServerTab, [label: string, icon: IconName, about: string, finds: string]> = {
    overview: ['Overview', 'overview', 'Load, disk and what runs on it', 'memory cpu sites cost'],
    sites: ['Sites', 'site', 'Every site on this server', 'apps down'],
    access: ['Access', 'ssh-key', 'SSH keys and how Sokmo signs in', 'host fingerprint agent user'],
    updates: ['Updates', 'refresh', 'Ubuntu, PHP and restarts', 'security packages reboot versions install'],
    settings: ['Settings', 'settings', 'Name, warnings and remove', 'limits address rename delete about'],
};

export const partLabel = (tab: ServerTab) => names[tab][0];

type Facts = Pick<ServerShowPageProps, 'server' | 'sites' | 'tab' | 'updates' | 'reading'>;

/** The parts of a server's page, settings last. Each has an address of its own. */
export function serverParts({ server, sites, tab, updates, reading }: Facts): PlacePart<ServerTab>[] {
    const counts: Partial<Record<ServerTab, PartCount>> = {
        sites: { value: sites.filter((site) => site.status === 'down').length, tone: 'bad', words: 'down' },
        access: {
            value: [server.agent_error, server.agent_update_error].filter(Boolean).length,
            tone: 'warn',
            words: 'to look at',
        },
        updates: {
            value: updatesToDo({ server, updates, reading }),
            tone: 'warn',
            words: 'to do',
        },
    };
    return (['overview', 'sites', 'access', 'updates', 'settings'] as const)
        .filter((part) => part !== 'sites' || sites.length > FEW_SITES || tab === 'sites')
        .map((part) => ({
            tab: part,
            label: names[part][0],
            icon: names[part][1],
            about: names[part][2],
            finds: names[part][3],
            href: tabHref(server.id, part),
            count: counts[part]?.value ? counts[part] : undefined,
        }));
}
