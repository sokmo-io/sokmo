import type { ComponentProps } from 'react';

import { ProviderMark } from '@/components/icons/Chips';
import { HowFull } from '@/components/PlaceCard';
import { PlaceMenu } from '@/components/PlaceMenu';
import { AddressRow } from '@/components/ServerAddress';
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
    const { server, sites, disk, reading, stopped, tab } = page;
    const switcher = useServerSwitcher(server, tab);
    return (
        <PlaceMenu
            kind="This server"
            name={server.name}
            look={serverAnswer(server, sites, disk, reading, stopped).look}
            mark={<ProviderMark provider={server.provider} size={20} />}
            foot={
                <>
                    <AddressRow ip={server.ip_address} sshPort={server.ssh_port} />
                    <HowFull reading={server.unreachable_since ? null : reading} />
                </>
            }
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
