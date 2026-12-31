import type { ReactNode } from 'react';

import { Card } from '@/components/Card';
import { DropletProgress } from '@/components/DropletProgress';
import { PageHeader } from '@/components/PageHeader';
import { ReadOnlyNote } from '@/components/server/bits';
import { BeforeQuestion } from '@/components/server/BeforeQuestion';
import { ConnectPicture, ConnectSteps, Waiting, WaitingFor } from '@/components/server/Connect';
import { EditServer, ServerProject } from '@/components/server/EditServer';
import { FoundQuestion } from '@/components/server/Found';
import { RemoveServerButton } from '@/components/server/RemoveServer';
import { SeenAddress } from '@/components/server/SeenAddress';
import { RoleChip } from '@/components/ServerRole';
import type { ChecklistItem } from '@/components/Steps';
import { useServerSwitcher } from '@/hooks/useServerSwitcher';
import { FormLayout } from '@/layouts/FormLayout';
import type { SetupScreen } from '@/lib/serverSetup';
import type { ServerDetail } from '@/types/models';

import { ConfirmAccess } from './ConfirmAccess';
import { ConfirmAddress } from './ConfirmAddress';
import type { ServerSetup } from './useServerSetup';

interface Props {
    server: ServerDetail;
    setup: ServerSetup;
    /** The steps of the setup, which a new droplet shows already. */
    items: ChecklistItem[];
    canManage: boolean;
}

function Header({ server, screen, canManage }: Omit<Props, 'setup' | 'items'> & { screen: SetupScreen }) {
    const switcher = useServerSwitcher(server, null);
    const project = <ServerProject key={server.id} server={server} manage={canManage} />;
    const access = screen === 'access';
    // Without a connection somebody typed the address, so the page says which one it is.
    const typed = access && !server.connection;
    const titles: Record<SetupScreen, ReactNode> = {
        droplet: <span className="font-mono tracking-[-0.02em]">{server.name}</span>,
        connect: 'Connect your server',
        'seen-address': 'Connect your server',
        'confirm-address': 'Confirm server address',
        found: 'Connect your server',
        access: server.name,
    };
    return (
        <PageHeader
            icon="server"
            crumbs={[
                { label: 'Servers', href: '/servers' },
                { label: server.name, switcher },
            ]}
            title={titles[screen]}
            description={typed ? `${server.ip_address}:${server.ssh_port}` : undefined}
            badge={typed || screen === 'droplet' ? <RoleChip role={server.role} /> : undefined}
            actions={
                access ? (
                    <>
                        {project}
                        {server.status === 'waiting' && canManage && <EditServer server={server} />}
                    </>
                ) : (
                    project
                )
            }
        />
    );
}

/** What was on the server before this setup. An earlier Sokmo is the first thing to answer. */
function WhatIsThere({ server, canManage }: Pick<Props, 'server' | 'canManage'>) {
    const { before, programs = [] } = server.found ?? {};
    if (!canManage) {
        return (
            <ReadOnlyNote>
                {before
                    ? 'This server was in Sokmo before. An owner or admin says whether to connect it.'
                    : 'Other programs run on this server. An owner or admin says what happens to them.'}
            </ReadOnlyNote>
        );
    }
    if (before) return <BeforeQuestion key={before.key} server={server} before={before} />;
    return <FoundQuestion key={programs.map(({ name }) => name).join()} server={server} />;
}

function Question({ server, setup, items, canManage }: Props) {
    const { screen, reveal, starting } = setup;
    if (screen === 'droplet' && server.droplet) {
        return (
            <DropletProgress
                server={server}
                droplet={server.droplet}
                setup={items}
                canManage={canManage}
                onCommand={setup.takeCommand}
                remove={<RemoveServerButton server={server} disabled={false} />}
            />
        );
    }
    if (screen === 'connect') {
        return canManage ? <Waiting key={server.id} server={server} reveal={reveal} /> : <WaitingFor server={server} />;
    }
    if (screen === 'seen-address') {
        return (
            <>
                <SeenAddress server={server} reveal={reveal} />
                {canManage && <RemoveServerButton server={server} disabled={false} />}
            </>
        );
    }
    if (screen === 'confirm-address' && server.connection?.confirmation) {
        return (
            <>
                <ConfirmAddress confirmation={server.connection.confirmation} setup={setup} />
                {canManage && <RemoveServerButton server={server} disabled={starting} />}
            </>
        );
    }
    const found = screen === 'found';
    if (!found && !canManage) return <ReadOnlyNote>An owner or admin needs to confirm access.</ReadOnlyNote>;
    return (
        <FormLayout level aside={<ConnectSteps server={server} reveal={reveal} />}>
            <Card className="flex flex-col">
                {(found || server.connection) && (
                    <ConnectPicture
                        server={server}
                        line="connected"
                        note={found ? 'Connected. It needs your answer' : undefined}
                    />
                )}
                {found ? (
                    <div className="p-4">
                        <WhatIsThere server={server} canManage={canManage} />
                    </div>
                ) : (
                    <ConfirmAccess server={server} setup={setup} />
                )}
            </Card>
        </FormLayout>
    );
}

/** One question at a time until the setup can start. It has the page for itself. */
export function SetupQuestion({ screen, ...props }: Props & { screen: SetupScreen }) {
    return (
        <>
            <Header server={props.server} screen={screen} canManage={props.canManage} />
            <Question {...props} />
        </>
    );
}
