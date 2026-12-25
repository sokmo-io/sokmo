import type { ServerDetail } from '@/types/models';
import type { ServerLists, ServerShowPageProps, ServerTab } from '@/types/pages';

import type { PartCount, PlacePart } from './placeParts';
import { updatesToDo } from './serverRestarts';
import type { IconName } from './status';

/** Up to this many sites are rows on the overview. More are cells there. */
export const FEW_SITES = 5;

export const tabHref = (id: string, tab: ServerTab) => `/servers/${id}${tab === 'overview' ? '' : `/${tab}`}`;

/** A database is made together with its site, on this server. */
export const newDatabaseHref = ({ id, role }: Pick<ServerDetail, 'id' | 'role'>) =>
    `/sites/create?${role === 'database' ? 'database_server' : 'server'}=${id}`;

const names: Record<ServerTab, [label: string, icon: IconName, about: string, finds: string]> = {
    overview: ['Overview', 'overview', 'Load, disk and what runs on it', 'memory cpu cost'],
    sites: ['Sites', 'site', 'Every site on this server', 'apps down'],
    databases: ['Databases', 'database', 'Whose they are and how large', 'postgresql mysql mariadb size'],
    backups: ['Backups', 'history', 'Last nights, schedules and copies', 'restore storage'],
    access: ['Access', 'ssh-key', 'SSH keys and how Sokmo signs in', 'host fingerprint agent user'],
    security: [
        'Security',
        'security',
        'What is safe, and what to look at',
        'firewall ports passwords checks hardening',
    ],
    updates: ['Updates', 'refresh', 'Ubuntu, PHP and restarts', 'security packages reboot versions install'],
    tuning: ['Tuning', 'gauge', 'How it fits its sites', 'speed performance memory socket database faster'],
    logs: [
        'Logs',
        'logs',
        'Web server, system, agent and sites',
        'errors journal caddy nginx postgresql mysql mariadb live',
    ],
    settings: ['Settings', 'settings', 'Name, warnings and remove', 'limits address rename delete about'],
};

export const partLabel = (tab: ServerTab) => names[tab][0];

const order = Object.keys(names) as ServerTab[];

/** Whether a server has this page. Sites, databases and backups are there once it has one to list. */
export const hasTab = (tab: ServerTab, lists?: ServerLists) =>
    tab === 'sites' || tab === 'databases' || tab === 'backups' ? lists?.[tab] === true : true;

type Facts = Pick<
    ServerShowPageProps,
    'server' | 'sites' | 'tab' | 'lists' | 'updates' | 'reading' | 'can_manage' | 'security_count'
>;

/** The parts of a server's page, settings last. Each has an address of its own. */
export function serverParts({
    server,
    sites,
    tab,
    lists,
    updates,
    reading,
    can_manage,
    security_count,
}: Facts): PlacePart<ServerTab>[] {
    const counts: Partial<Record<ServerTab, PartCount>> = {
        sites: { value: sites.filter((site) => site.status === 'down').length, tone: 'bad', words: 'down' },
        access: {
            value: [server.agent_error, server.agent_update_error].filter(Boolean).length,
            tone: 'warn',
            words: 'to look at',
        },
        security: { value: security_count ?? 0, tone: 'warn', words: 'to look at' },
        updates: {
            value: updatesToDo({ server, updates, reading }),
            tone: 'warn',
            words: 'to do',
        },
    };
    return (
        order
            .filter((part) => part === tab || hasTab(part, lists))
            // The lines can be about everything on the server.
            .filter((part) => part !== 'logs' || can_manage)
            .map((part) => ({
                tab: part,
                label: names[part][0],
                icon: names[part][1],
                about: names[part][2],
                finds: names[part][3],
                href: tabHref(server.id, part),
                count: counts[part]?.value ? counts[part] : undefined,
            }))
    );
}
