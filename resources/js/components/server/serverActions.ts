import { router } from '@inertiajs/react';

import { copyText, sshCommand } from '@/components/Ident';
import type { MenuItem } from '@/components/Menu';
import { addProgramHref, hasSecondProgram } from '@/lib/databasePrograms';
import { plural } from '@/lib/format';
import { newDatabaseHref, partLabel } from '@/lib/serverParts';
import type { ServerShowPageProps } from '@/types/pages';

import { askForProgram } from './ServerPrograms';
import { openAll } from './ServerScope';

/** What a person can do from the top of a server's page, on the tab that is open. */
export function serverActions(page: ServerShowPageProps, hasOthers: boolean) {
    const { server, sites, tab = null, can_manage: canManage } = page;
    const ready = server.status === 'ready';
    const available = ready && !server.unreachable_since;
    const shared = hasOthers && (tab === 'sites' || tab === 'backups') ? tab : null;
    // What is about the whole server stands on its first page. The others have only what is about them.
    const whole = tab === null || tab === 'overview';
    // Where it cannot be added, a card on the Databases page says why.
    const offers = page.database_programs?.offers ?? [];
    const addsProgram =
        available &&
        canManage &&
        !hasSecondProgram(server.programs) &&
        (offers.length === 0 || offers.some(({ refusal }) => !refusal));
    const add =
        !available || !canManage || server.new_sites === false
            ? null
            : tab === 'databases'
              ? { label: 'Add a database', icon: 'database' as const, href: newDatabaseHref(server) }
              : sites.length > 0 && (tab === 'overview' || tab === 'sites')
                ? { label: 'Create a site', icon: 'site' as const, href: `/sites/create?server=${server.id}` }
                : null;
    return { ready, available, shared, whole, addsProgram, add };
}

export type ServerActions = ReturnType<typeof serverActions>;

/** `onRestart` shows the command that restarts the server. */
export function serverMenu(
    { server, sites, tab = null, can_manage: canManage }: ServerShowPageProps,
    actions: ServerActions,
    { hasOthers, wide, onRestart }: { hasOthers: boolean; wide: boolean; onRestart: () => void },
): MenuItem[] {
    const { ready, available, shared, whole, addsProgram } = actions;
    const ssh = sshCommand(server.ip_address, server.ssh_port);
    return [
        ...(shared && !wide
            ? [
                  {
                      label: `${partLabel(shared)} of all servers`,
                      icon: 'grid' as const,
                      detail: 'With the same search and filters',
                      onSelect: () => openAll(shared),
                  },
              ]
            : []),
        ...(tab === 'security' && hasOthers
            ? [
                  {
                      label: 'Security of all servers',
                      icon: 'grid' as const,
                      onSelect: () => router.visit('/servers/security'),
                  },
              ]
            : []),
        ...(!whole || (ready && !available)
            ? []
            : [
                  {
                      label: 'Copy IP address',
                      icon: 'server' as const,
                      detail: server.ip_address,
                      onSelect: () => copyText(server.ip_address, 'the IP address'),
                  },
                  {
                      label: 'Copy SSH command',
                      icon: 'terminal' as const,
                      detail: ssh,
                      onSelect: () => copyText(ssh, 'the SSH command'),
                  },
              ]),
        ...(addsProgram && (whole || (tab === 'databases' && !wide))
            ? [
                  {
                      label: 'Add MySQL or MariaDB',
                      icon: 'database' as const,
                      detail: 'Beside what this server has',
                      onSelect: () =>
                          tab === 'databases' ? askForProgram() : router.visit(addProgramHref(server.id, 'mysql')),
                  },
              ]
            : []),
        ...(whole && available && canManage
            ? [
                  {
                      label: 'Get the restart command',
                      icon: 'restart' as const,
                      detail: sites.length > 0 ? `${plural(sites.length, 'site')} down for about 40\u00a0s` : undefined,
                      onSelect: () => onRestart(),
                  },
              ]
            : []),
    ];
}
