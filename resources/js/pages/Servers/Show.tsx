import { useState } from 'react';

import { sshCommand } from '@/components/Ident';
import { AuthorizeByHand } from '@/components/server-setup/AuthorizeByHand';
import { SetupProgress } from '@/components/server-setup/SetupProgress';
import { SetupQuestion } from '@/components/server-setup/SetupQuestion';
import { useServerSetup } from '@/components/server-setup/useServerSetup';
import { FixDialog, type FixKind } from '@/components/server/FixDialog';
import { HostKeyCard } from '@/components/server/HostKey';
import { RemoveServer } from '@/components/server/RemoveServer';
import { ServerHeader } from '@/components/server/ServerHeader';
import { ServerSites } from '@/components/server/ServerSites';
import { ServerTabPanel } from '@/components/server/ServerTabPanel';
import { useOldPlaces } from '@/components/server/useOldPlaces';
import { useServerPolls } from '@/components/server/useServerPolls';
import { setupChecklist, setupStop } from '@/lib/serverSetup';
import { overviewAnswer } from '@/lib/serverState';
import type { ServerShowPageProps } from '@/types/pages';

/*
 * One server: its state, address and buttons, and under them the tabs. While
 * it is set up, or its host key is not known, there are no tabs: the page has
 * the one thing to do on top, and the steps as a timeline.
 */
export default function ServersShow(page: ServerShowPageProps) {
    const { server, steps = [], sites, databases = [], can_manage: canManage } = page;
    /** The server-side fix whose command dialog is open. */
    const [fix, setFix] = useState<FixKind | null>(null);
    const setup = useServerSetup(server, canManage);
    useOldPlaces(server.id, page.tab ?? null);
    useServerPolls(page, setup.screen === 'droplet');

    const waiting = server.status === 'waiting';
    const ready = server.status === 'ready';
    const failed = server.status === 'failed';
    const pinned = Boolean(server.host_key_fingerprint);
    const items = setupChecklist(steps, waiting);
    if (setup.screen) {
        return (
            <SetupQuestion screen={setup.screen} server={server} setup={setup} items={items} canManage={canManage} />
        );
    }

    const answer = overviewAnswer(page);
    if (server.status === 'unknown') {
        return (
            <>
                <ServerHeader page={page} answer={answer} onRestart={() => setFix('restart')} />
                {sites.length > 0 && <ServerSites server={server} sites={sites} />}
            </>
        );
    }
    return (
        <>
            <ServerHeader page={page} answer={answer} onRestart={() => setFix('restart')} />
            {!pinned && !failed && <HostKeyCard server={server} mismatch={false} />}
            {waiting && <AuthorizeByHand server={server} setup={setup} items={items} canManage={canManage} />}
            {(server.status === 'provisioning' || failed) && (
                <SetupProgress server={server} steps={steps} items={items} setup={setup} canManage={canManage} />
            )}
            {ready && (
                <ServerTabPanel page={page} answer={answer} setup={steps.length > 0 ? items : []} onFix={setFix} />
            )}
            {!ready && (
                <>
                    {sites.length > 0 && <ServerSites server={server} sites={sites} />}
                    {(pinned || failed) && (
                        <HostKeyCard server={server} mismatch={setupStop(server, steps) === 'identity'} />
                    )}
                    {canManage && (
                        <RemoveServer
                            server={server}
                            sites={sites}
                            databases={databases.length}
                            logins={page.logins_elsewhere}
                        />
                    )}
                </>
            )}
            {ready && (
                <FixDialog
                    kind={fix}
                    onClose={() => setFix(null)}
                    server={server.name}
                    ssh={sshCommand(server.ip_address, server.ssh_port)}
                    sites={sites}
                    updates={page.updates}
                />
            )}
        </>
    );
}
