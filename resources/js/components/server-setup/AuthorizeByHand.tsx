import { Card, CardHeader } from '@/components/Card';
import { CommandBox } from '@/components/CommandBox';
import { Banner } from '@/components/FormAlert';
import { InlineCode, PublicKey, ReadOnlyNote } from '@/components/server/bits';
import { StepChecklist, type ChecklistItem } from '@/components/Steps';
import { FormLayout } from '@/layouts/FormLayout';
import { authorizeCommand } from '@/lib/serverSetup';
import type { ServerDetail } from '@/types/models';

import { StartAccess } from './StartAccess';
import type { ServerSetup } from './useServerSetup';

/** The number of an instruction, in a small ring like the timeline's markers. */
function StepNumber({ n }: { n: number }) {
    return (
        <span
            aria-hidden="true"
            className="nums grid size-[22px] shrink-0 place-items-center rounded-full border border-line-strong text-[11px] font-medium text-fg-2"
        >
            {n}
        </span>
    );
}

/** A server that was typed in: its root user gets Sokmo's key by hand, then the setup starts. */
export function AuthorizeByHand({
    server,
    setup,
    items,
    canManage,
}: {
    server: ServerDetail;
    setup: ServerSetup;
    items: ChecklistItem[];
    canManage: boolean;
}) {
    return (
        <FormLayout
            aside={
                <Card>
                    <CardHeader title="What happens next" icon="system" description="Provisioning steps" />
                    <StepChecklist items={items} waterfall />
                </Card>
            }
        >
            <Card as="section" aria-labelledby="access-title">
                <CardHeader
                    id="access-title"
                    icon="ssh-key"
                    title="Authorize Sokmo, then press Start"
                    description="two steps, then the server sets itself up"
                />
                <ol className="flex list-none flex-col divide-y divide-line-muted border-t border-line">
                    <li className="flex gap-3 px-4 py-4">
                        <StepNumber n={1} />
                        <div className="flex min-w-0 flex-auto flex-col gap-2.5">
                            <p className="text-[13px] leading-relaxed">
                                Add Sokmo&apos;s key to <strong className="font-semibold">root</strong>&apos;s{' '}
                                <InlineCode>~/.ssh/authorized_keys</InlineCode> on{' '}
                                <InlineCode>{server.ip_address}</InlineCode>. On DigitalOcean you can also paste it as
                                an SSH key when you create the droplet.
                            </p>
                            {server.public_key ? (
                                <>
                                    <PublicKey value={server.public_key} />
                                    <p className="text-[12.5px] text-fg-muted">
                                        Already on the server as root? This adds the key and nothing else:
                                    </p>
                                    <CommandBox value={authorizeCommand(server.public_key)} label="Copy command" />
                                </>
                            ) : (
                                <Banner tone="danger">
                                    This server has no key yet. Reload the page; if it stays empty, add the server
                                    again.
                                </Banner>
                            )}
                        </div>
                    </li>
                    <li className="flex gap-3 px-4 py-4">
                        <StepNumber n={2} />
                        <div className="flex min-w-0 flex-auto flex-col items-start gap-3">
                            <p className="text-[13px] leading-relaxed">
                                Press Start. Sokmo connects over SSH
                                {server.ssh_port && server.ssh_port !== 22 ? ` on port ${server.ssh_port}` : ''} and
                                works through the eight steps below.
                            </p>
                            {canManage ? (
                                <StartAccess
                                    server={server}
                                    setup={setup}
                                    label="Start provisioning"
                                    icon="deploy"
                                    disabled={!server.host_key_fingerprint}
                                />
                            ) : (
                                <ReadOnlyNote>Only owners and admins can start provisioning.</ReadOnlyNote>
                            )}
                        </div>
                    </li>
                </ol>
            </Card>
        </FormLayout>
    );
}
