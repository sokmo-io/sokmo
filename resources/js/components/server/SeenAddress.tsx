import { router } from '@inertiajs/react';
import { useState } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { FormAlert } from '@/components/FormAlert';
import { FormLayout } from '@/layouts/FormLayout';
import { formatList } from '@/lib/format';
import type { ServerDetail } from '@/types/models';

import { ConnectPicture, ConnectSteps } from './Connect';
import { EditServer } from './EditServer';

/** The server has no public address of its own, so an owner says whether the one that Sokmo saw is its address. */
export function SeenAddress({ server, reveal }: { server: ServerDetail; reveal: boolean }) {
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const { address, port, own = [], nonce } = server.connection?.confirmation ?? {};
    return (
        <FormLayout level aside={<ConnectSteps server={server} reveal={reveal} />}>
            <Card as="section" aria-labelledby="address-title" className="flex flex-col">
                <ConnectPicture server={server} line="connected" note="It answered. Confirm its address" />
                <div className="flex min-w-0 grow flex-col gap-4 p-4 sm:p-5">
                    <div className="grid gap-1.5">
                        <h2 id="address-title" className="text-[14px] leading-5 font-semibold text-fg">
                            Is this the address of your server?
                        </h2>
                        <p className="font-mono text-[20px] leading-7 text-fg [overflow-wrap:anywhere]">{address}</p>
                    </div>
                    <div className="prose-width grid gap-2 text-ui text-fg-muted">
                        <p>
                            The command called Sokmo from there. The server itself{' '}
                            {own.length > 0 ? `knows only ${formatList(own)}` : 'names no public address'}, as on clouds
                            that keep the public address outside the machine.
                        </p>
                        <p>
                            Compare it with the address that your provider shows. Sokmo then signs in there once, at
                            port {port}, and goes on only when this server answers.
                        </p>
                    </div>
                    <FormAlert messages={[error]} />
                    <ActionBar className="mt-auto">
                        <EditServer server={server} manual />
                        <Button
                            variant="primary"
                            loading={busy}
                            onClick={() =>
                                router.post(
                                    `/servers/${server.id}/connect/confirm`,
                                    { nonce },
                                    {
                                        onStart: () => {
                                            setBusy(true);
                                            setError(null);
                                        },
                                        onFinish: () => setBusy(false),
                                        onError: (errors) =>
                                            setError(Object.values(errors)[0] ?? 'Reload and try again.'),
                                    },
                                )
                            }
                        >
                            Use this address
                        </Button>
                    </ActionBar>
                </div>
            </Card>
        </FormLayout>
    );
}
