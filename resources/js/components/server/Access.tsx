import { router, usePage } from '@inertiajs/react';
import { useState } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Banner, FormAlert } from '@/components/FormAlert';
import { ChevronRight } from '@/components/icons';
import type { ServerDetail } from '@/types/models';
import type { ServerShowPageProps } from '@/types/pages';

import { InlineCode, PublicKey, Summary } from './bits';
import { HostKeyCard } from './HostKey';

/** How Sokmo gets into the server, and how it knows that it is the right one. */
export function Access({ page }: { page: ServerShowPageProps }) {
    const { server, panel_ip_missing } = page;
    return (
        <>
            {panel_ip_missing && <PanelAddress />}
            <PanelAccess server={server} canManage={page.can_manage} />
            {server.host_key_fingerprint && <HostKeyCard server={server} mismatch={false} />}
        </>
    );
}

function PanelAccess({ server, canManage }: { server: ServerDetail; canManage: boolean }) {
    const pageErrors = usePage().props.errors as Record<string, string | undefined> | undefined;
    const [busy, setBusy] = useState(false);
    return (
        <Card>
            <CardHeader icon="ssh-key" title="Panel SSH access" />
            <div className="flex flex-col items-start gap-3 px-4 pb-4 text-[13px] text-fg-muted" aria-live="polite">
                {server.ssh_user === 'sokmo' && !server.public_key ? (
                    <>
                        <p>
                            Sokmo connects as <InlineCode>sokmo</InlineCode>. SSH uses keys only. Your server controls
                            root access.
                        </p>
                        <p>
                            Sokmo agent <InlineCode>{server.agent_version ?? 'not checked yet'}</InlineCode>
                            {server.agent_version && !server.agent_update_error ? (
                                ', kept current from apt.sokmo.io.'
                            ) : (
                                <>
                                    . Sokmo checks it every five minutes and updates it to at least{' '}
                                    <InlineCode>{server.agent_required}</InlineCode>.
                                </>
                            )}
                        </p>
                        <FormAlert title="Couldn’t update the agent" messages={[server.agent_update_error]} />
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
                                    loadingText="Switching…"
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
            </div>
        </Card>
    );
}

/** SOKMO_PANEL_IP is not set. */
function PanelAddress() {
    return (
        <section aria-labelledby="panel-ip-title">
            <Banner tone="warning" title={<span id="panel-ip-title">fail2ban may lock the panel out</span>}>
                <p>Sokmo doesn’t know its own public IP, so a few failed SSH logins could get it banned.</p>
                <details className="group mt-1.5">
                    <summary className="inline-flex min-h-7 cursor-pointer list-none items-center gap-1 rounded-sm font-medium text-fg hover:underline hover:underline-offset-4 [&::-webkit-details-marker]:hidden">
                        <ChevronRight
                            size={14}
                            aria-hidden="true"
                            className="ui-chevron shrink-0 text-fg-2 group-open:rotate-90"
                        />
                        How to fix
                    </summary>
                    <p className="mt-1 max-w-[68ch] pl-[18px] leading-relaxed text-fg-muted">
                        Set <InlineCode>SOKMO_PANEL_IP</InlineCode> in the panel’s <InlineCode>.env</InlineCode> to its
                        public address (several are fine, comma-separated), then restart the panel. The server’s
                        fail2ban then allow-lists it, and deploys keep working after a few failed logins.
                    </p>
                </details>
            </Banner>
        </section>
    );
}
