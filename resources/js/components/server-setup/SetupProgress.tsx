import { Card, CardHeader } from '@/components/Card';
import { CommandBox } from '@/components/CommandBox';
import { dropletSteps } from '@/components/DropletProgress';
import { NextStep } from '@/components/FirstRun';
import { GuideLink } from '@/components/GuideLink';
import { PublicKey, Summary } from '@/components/server/bits';
import { ConnectPicture, ConnectSteps } from '@/components/server/Connect';
import { SetupBar } from '@/components/ServerRack';
import { StepChecklist, type ChecklistItem } from '@/components/Steps';
import { FormLayout } from '@/layouts/FormLayout';
import { cn } from '@/lib/cn';
import {
    authorizeCommand,
    connectionChecks,
    keepsConnectSteps,
    setupStop,
    stepsDone,
    type SetupStop,
} from '@/lib/serverSetup';
import type { ProvisionStep, ServerDetail } from '@/types/models';

import { RetrySetup } from './RetrySetup';
import type { ServerSetup } from './useServerSetup';

const stops: Record<SetupStop, string> = {
    identity: 'Stopped: this server’s identity changed',
    unreachable: 'Couldn’t reach your server over SSH',
    restart: 'Setup stopped at the restart',
    step: 'Setup stopped',
};

function whatNow(stop: SetupStop, { ssh_port }: ServerDetail): string {
    switch (stop) {
        case 'identity':
            return 'The server answered with a different SSH host key than the one Sokmo trusted, so nothing was sent to it. Read “SSH host key” below before you retry.';
        case 'unreachable':
            return `Allow SSH from the panel through your provider’s firewall on port ${ssh_port ?? 22}. Check that SSH is running, then retry.`;
        case 'restart':
            return 'A new server restarts once to use the updates of Ubuntu. Retry looks for it again and does not restart it a second time.';
        case 'step':
            return 'One step failed, so setup stopped there. Fix what it needs on the server, then retry: setup resumes at the step that failed.';
    }
}

/** The setup while it runs, or where it stopped and what to do about it. */
export function SetupProgress({
    server,
    steps,
    items,
    setup,
    canManage,
}: {
    server: ServerDetail;
    steps: ProvisionStep[];
    items: ChecklistItem[];
    setup: ServerSetup;
    canManage: boolean;
}) {
    const stop = setupStop(server, steps);
    const failed = stop !== null;
    const provisioning = !failed;
    const hostKeyMismatch = stop === 'identity';
    const pinned = Boolean(server.host_key_fingerprint);
    const { droplet } = server;
    const connected = keepsConnectSteps(server);
    const checks = connectionChecks(server);
    const done = stepsDone(items);
    return (
        <FormLayout aside={connected && <ConnectSteps server={server} reveal={setup.reveal} />}>
            <Card as="section" aria-labelledby="setup-title" className={cn(failed && 'border-danger-line')}>
                {connected && provisioning && <ConnectPicture server={server} line="connected" />}
                <CardHeader
                    icon="server"
                    id="setup-title"
                    title={stop ? stops[stop] : 'Setting up the server'}
                    actions={
                        <span className="num text-[11.5px] text-fg-muted">
                            {done}/{items.length} steps
                        </span>
                    }
                />
                <div className="flex flex-col gap-3 px-4 pb-3">
                    <p className="prose-width text-[12.5px] leading-relaxed text-fg-muted">
                        {stop
                            ? whatNow(stop, server)
                            : server.setup_waits
                              ? 'Waiting to start. Sokmo sets up a few servers at a time. You can leave this page.'
                              : 'This takes a few minutes. You can leave this page; setup keeps going and every step is logged.'}
                    </p>
                    {failed && !hostKeyMismatch && canManage && <GuideLink to="connect-trouble" className="-mt-2" />}
                    <SetupBar total={items.length} done={done} failed={failed} waits={server.setup_waits} />
                    {failed && server.provision_error && !canManage && (
                        <p className="text-[12.5px] leading-relaxed text-fg-2">{server.provision_error}</p>
                    )}
                    {failed && server.provision_error && canManage && (
                        <pre className="rounded-md border border-danger-line bg-danger-muted px-3 py-2.5 font-mono text-[11.5px] leading-relaxed whitespace-pre-wrap text-danger-fg [overflow-wrap:anywhere]">
                            {server.provision_error}
                        </pre>
                    )}
                </div>
                <div aria-live="polite" className="border-t border-line">
                    <StepChecklist
                        items={[
                            ...(droplet ? dropletSteps(droplet, true) : []),
                            ...(connected ? [] : checks),
                            ...items,
                        ]}
                        reveal={setup.reveal && !connected ? checks.length : 0}
                        waterfall
                    />
                </div>
                {failed && !hostKeyMismatch && server.public_key && (
                    <details className="group border-t border-line">
                        <Summary>Couldn’t connect? Check Sokmo’s key is on the server</Summary>
                        <div className="flex flex-col gap-2 px-4 pb-4">
                            <PublicKey value={server.public_key} />
                            <CommandBox value={authorizeCommand(server.public_key)} label="Copy command" />
                        </div>
                    </details>
                )}
                {failed && (
                    <RetrySetup server={server} setup={setup} canManage={canManage} mismatch={hostKeyMismatch} />
                )}
            </Card>
            {pinned && provisioning && <NextStep after="server" id={server.id} />}
        </FormLayout>
    );
}
