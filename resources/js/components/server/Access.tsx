import { router, usePage } from '@inertiajs/react';
import { useState } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card, CardHeader, CardBody } from '@/components/Card';
import { CommandBox } from '@/components/CommandBox';
import { Banner, FormAlert } from '@/components/FormAlert';
import { sshCommand } from '@/components/Ident';
import type { ServerDetail } from '@/types/models';
import type { ServerShowPageProps } from '@/types/pages';

import { InlineCode, PublicKey, Summary } from './bits';
import { HostKeyCard } from './HostKey';
import { KeyRepair } from './KeyRepair';

/** How Sokmo gets into the server, and how it knows that it is the right one. */
export function Access({ page }: { page: ServerShowPageProps }) {
    const { server } = page;
    const changed = server.connection_problem === 'host_key';
    const hostKey = server.host_key_fingerprint && <HostKeyCard server={server} mismatch={changed} />;
    return (
        <>
            {changed && hostKey}
            {server.key_repair && <KeyRepair server={server} command={server.key_repair} />}
            <OwnLogin server={server} />
            <PanelAccess server={server} canManage={page.can_manage} />
            {!changed && hostKey}
        </>
    );
}

function OwnLogin({ server }: { server: ServerDetail }) {
    return (
        <Card>
            <CardHeader icon="terminal" title="Log in yourself" />
            <CardBody className="flex flex-col gap-3 text-[13px] text-fg-muted">
                <p className="max-w-[68ch]">
                    Run this in a terminal on a computer whose SSH key is on this server. It does not ask for a
                    password.
                </p>
                <CommandBox value={sshCommand(server.ip_address, server.ssh_port)} label="Copy" />
            </CardBody>
        </Card>
    );
}

function PanelAccess({ server, canManage }: { server: ServerDetail; canManage: boolean }) {
    const pageErrors = usePage().props.errors as Record<string, string | undefined> | undefined;
    const [busy, setBusy] = useState(false);
    return (
        <Card>
            <CardHeader icon="ssh-key" title="Panel SSH access" />
            <CardBody className="flex flex-col items-start gap-3 text-[13px] text-fg-muted" aria-live="polite">
                {server.agent_phase === 'unknown' ? (
                    <Banner tone="warning" title="Agent switch · Unknown">
                        Update Sokmo to continue the switch.
                    </Banner>
                ) : server.ssh_user === 'sokmo' && !server.public_key ? (
                    <>
                        {server.runs_panel ? (
                            <p>The panel runs here and has its own key. Your ways to sign in stay as you set them.</p>
                        ) : (
                            <p>
                                Sokmo connects as <InlineCode>sokmo</InlineCode>. SSH uses keys only. Your server
                                controls root access.
                            </p>
                        )}
                        {server.agent_repair ? (
                            <div className="flex w-full min-w-0 flex-col gap-3">
                                <Banner tone="warning" role="status" title={server.agent_repair.title}>
                                    {server.agent_repair.reason}
                                </Banner>
                                <CommandBox value={server.agent_repair.command} label="Copy" />
                            </div>
                        ) : (
                            <>
                                <p>
                                    Sokmo agent <InlineCode>{server.agent_version ?? 'not checked yet'}</InlineCode>
                                    {server.agent_too_new ? (
                                        '. Your sites go on, but Sokmo can change nothing on this server.'
                                    ) : server.agent_version && !server.agent_update_error ? (
                                        ', kept current from apt.sokmo.io.'
                                    ) : (
                                        <>
                                            . Sokmo checks it every five minutes and updates it to at least{' '}
                                            <InlineCode>{server.agent_required}</InlineCode>.
                                        </>
                                    )}
                                </p>
                                <FormAlert
                                    title={server.agent_too_new ? 'Update Sokmo' : 'Couldn’t update the agent'}
                                    messages={[server.agent_update_error]}
                                />
                            </>
                        )}
                    </>
                ) : (
                    <>
                        {server.ssh_user === 'sokmo' ? (
                            <p>Sokmo verified the agent. Finish switching to retire the panel’s root key.</p>
                        ) : (
                            <p className="prose-width">
                                Sokmo connects as root. Switching replaces the panel’s root key with a restricted agent
                                key and reapplies each site’s services. SSH will accept keys only. Your own SSH keys
                                stay in place.
                            </p>
                        )}
                        <FormAlert
                            title="Couldn’t switch to the agent"
                            messages={[server.agent_error, pageErrors?.server]}
                        />
                        {canManage && server.agent_error && server.public_key && (
                            <details>
                                <Summary>Check the panel’s bootstrap key</Summary>
                                <PublicKey value={server.public_key} />
                            </details>
                        )}
                        {canManage && (
                            <ActionBar>
                                <Button
                                    loading={server.switching_agent || busy}
                                    loadingText="Switching"
                                    onClick={() =>
                                        router.post(
                                            `/servers/${server.id}/agent`,
                                            {},
                                            {
                                                preserveScroll: true,
                                                onStart: () => setBusy(true),
                                                onFinish: () => setBusy(false),
                                            },
                                        )
                                    }
                                >
                                    Switch to the Sokmo agent
                                </Button>
                            </ActionBar>
                        )}
                    </>
                )}
            </CardBody>
        </Card>
    );
}
