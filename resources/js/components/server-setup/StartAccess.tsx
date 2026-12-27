import { RootAccess } from '@/components/server/RootAccess';
import { usePermissions } from '@/hooks/usePermissions';
import type { IconName } from '@/lib/status';
import type { ServerDetail } from '@/types/models';

import type { ServerSetup } from './useServerSetup';

/** How a person gets into the server later, and the button that starts its setup. */
export function StartAccess({
    server,
    setup,
    ...rest
}: {
    server: ServerDetail;
    setup: ServerSetup;
    blocked?: 'no-key' | 'no-sign-in';
    label?: string;
    icon?: IconName;
    disabled?: boolean;
}) {
    const { role } = usePermissions();
    return (
        <RootAccess
            key={`${server.id}${server.ip_address}:${server.ssh_port}`}
            server={server}
            owner={role === 'owner'}
            needed={server.provision_step < 4 && !server.console_access}
            starting={setup.starting}
            messages={[...new Set(setup.messages)]}
            onStart={setup.start}
            onKeyChange={setup.forgetError}
            {...rest}
        />
    );
}
