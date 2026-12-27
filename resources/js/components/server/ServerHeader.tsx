import { Link } from '@inertiajs/react';
import { useState } from 'react';

import { StateLabel } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Plus } from '@/components/icons';
import { Menu } from '@/components/Menu';
import { PageHeader } from '@/components/PageHeader';
import { PartPicker } from '@/components/PartPicker';
import { CheckNow } from '@/components/security/ServerSecurity';
import { useServerSwitcher } from '@/hooks/useServerSwitcher';
import { useWide } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { partLabel, serverParts } from '@/lib/serverParts';
import { keepsConnectSteps } from '@/lib/serverSetup';
import type { serverAnswer } from '@/lib/serverState';
import { lookFor, serverStatus, type StatusLook } from '@/lib/status';
import type { ServerShowPageProps } from '@/types/pages';

import { EditServer, ServerProject } from './EditServer';
import { serverActions, serverMenu } from './serverActions';
import { ServerFacts } from './ServerFacts';
import { askForProgram } from './ServerPrograms';
import { ServerScope, useHasOthers } from './ServerScope';

/** The name of the server, its state and what can be done from here. */
export function ServerHeader({
    page,
    answer,
    onRestart,
}: {
    page: ServerShowPageProps;
    answer: ReturnType<typeof serverAnswer>;
    onRestart: () => void;
}) {
    const { server, tab = null, can_manage: canManage } = page;
    const [facts, setFacts] = useState(false);
    const hasOthers = useHasOthers();
    const wide = useWide();
    const switcher = useServerSwitcher(server, tab);
    const actions = serverActions(page, hasOthers);
    const { ready, available, shared, whole, addsProgram, add } = actions;
    const menu = serverMenu(page, actions, { hasOthers, wide, onRestart });
    const waiting = server.status === 'waiting';
    // It keeps the picture and the steps of the page that connected it.
    const connecting = keepsConnectSteps(server) && server.status === 'provisioning';
    const look: StatusLook = waiting
        ? { label: 'Waiting for its key', tone: 'neutral', icon: 'ssh-key' }
        : ready
          ? answer.look
          : lookFor(serverStatus, server.status);
    const listed = tab === 'sites' || tab === 'databases' || tab === 'backups';
    // One solid button on a page: the answer has it before the header.
    const headerLeads = tab === 'sites' || tab === 'databases' || (tab === 'overview' && answer.trouble === null);

    return (
        <PageHeader
            icon="server"
            crumbs={[
                { label: 'Servers', href: '/servers' },
                { label: server.name, switcher },
            ]}
            title={<span className="font-mono tracking-[-0.02em]">{server.name}</span>}
            part={tab ? partLabel(tab) : undefined}
            badge={<StateLabel size="sm" look={look} />}
            pages={tab && <PartPicker name={server.name} tab={tab} parts={serverParts(page)} state={[look]} />}
            description={
                whole &&
                !connecting && <ServerFacts server={server} tab={tab} open={facts} onToggle={() => setFacts(!facts)} />
            }
            menu={
                (menu.length > 0 || add) && (
                    <>
                        {add && (
                            <Link
                                href={add.href}
                                aria-label={add.label}
                                title={add.label}
                                className={cn(
                                    'ui-press grid h-8 w-8 place-items-center rounded-md border lg:hidden pointer-coarse:h-9 pointer-coarse:w-9',
                                    headerLeads
                                        ? 'border-transparent bg-accent text-fg-on-accent'
                                        : 'border-line-strong/70 bg-subtle text-fg light:bg-panel',
                                )}
                            >
                                <Plus size={16} />
                            </Link>
                        )}
                        {menu.length > 0 && <Menu size="md" label={`More actions for ${server.name}`} items={menu} />}
                    </>
                )
            }
            actions={
                tab === 'security' && page.security ? (
                    available && canManage && <CheckNow server={server} report={page.security} />
                ) : ready ? (
                    (shared || add) && (
                        <>
                            {shared && <ServerScope list={shared} />}
                            {tab === 'databases' && addsProgram && (
                                <Button variant="default" icon={Plus} onClick={askForProgram}>
                                    Add MySQL or MariaDB
                                </Button>
                            )}
                            {add && (
                                <Button href={add.href} icon={add.icon} variant={headerLeads ? 'primary' : 'default'}>
                                    {add.label}
                                </Button>
                            )}
                        </>
                    )
                ) : (
                    <>
                        <ServerProject key={server.id} server={server} manage={canManage} />
                        {canManage && waiting && <EditServer server={server} />}
                    </>
                )
            }
            // There the button is a plus beside the name, so the pages come right after it.
            actionsClassName={
                listed || (ready && tab === 'overview')
                    ? 'max-lg:hidden'
                    : // The card stays where it was while the server waited.
                      connecting
                      ? 'max-sm:hidden'
                      : 'max-sm:justify-end!'
            }
        />
    );
}
