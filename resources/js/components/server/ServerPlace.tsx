import type { ComponentProps } from 'react';

import { PlaceMenu } from '@/components/PlaceMenu';
import { useServerSwitcher } from '@/hooks/useServerSwitcher';
import { serverParts } from '@/lib/serverParts';
import { serverAnswer } from '@/lib/serverState';
import type { ServerShowPageProps } from '@/types/pages';

/** The menu of a server, once it is set up. Before that its page has one thing to do. */
export function ServerPlace({
    page,
    back,
}: {
    page: ServerShowPageProps;
    back: ComponentProps<typeof PlaceMenu>['back'] | null;
}) {
    const { server, sites, disk, reading, tab } = page;
    const switcher = useServerSwitcher(server, tab && tab !== 'overview' ? `/${tab}` : '');
    return (
        <PlaceMenu
            kind="This server"
            name={server.name}
            look={serverAnswer(server, sites, disk, reading).look}
            back={back ?? { href: '/servers', label: 'Servers' }}
            switcher={switcher}
            items={serverParts(page).map(({ tab: part, ...item }) => ({
                ...item,
                current: part === tab && 'page',
                apart: part === 'settings',
            }))}
        />
    );
}
