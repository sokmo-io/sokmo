import { router } from '@inertiajs/react';
import { useEffect } from 'react';

import { useLivePoll } from '@/hooks/useLivePoll';
import type { ServerShowPageProps } from '@/types/pages';

/** Keeps the page of a server up to date. `creating`: DigitalOcean makes its droplet. */
export function useServerPolls(
    { server, tab, databases = [], database_sizes }: ServerShowPageProps,
    creating: boolean,
) {
    const { status, connection, switching_agent } = server;
    useLivePoll(
        Boolean(status === 'waiting' && connection?.active) ||
            Boolean(creating && server.droplet?.state !== 'failed') ||
            status === 'provisioning' ||
            switching_agent,
        2000,
        // Once it is set up, `tab` brings the pages of the server.
        ['server', 'steps', 'sites', 'logins_elsewhere', 'databases', 'fleet', 'tab'],
    );
    // The place of the server is beside every tab: its bars, and whether it answers. The overview asks for more.
    useLivePoll(
        status === 'ready' && !switching_agent && Boolean(tab) && tab !== 'overview',
        60_000,
        ['server', 'reading', 'fleet'],
        'pause',
    );

    // The server itself says how large its databases are, in its own time.
    const needsSizes =
        status === 'ready' &&
        !server.unreachable_since &&
        server.role === 'database' &&
        databases.length > 0 &&
        database_sizes === undefined;
    useEffect(() => {
        if (needsSizes) {
            router.reload({ only: ['database_sizes'] });
        }
    }, [server.id, needsSizes]);
}
