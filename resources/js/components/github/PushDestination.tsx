import { router } from '@inertiajs/react';
import { useState } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { Banner } from '@/components/FormAlert';
import type { GitHubShowPageProps } from '@/types/pages';

/** The panel of a webhook address: `https://panel.example.com/webhooks/github` is `panel.example.com`. */
const panelOf = (address: string) => address.replace(/^https:\/\/(.+)\/webhooks\/github$/, '$1');

/** Says that another panel gets the pushes, and offers to move them. Without an answer of GitHub it says nothing. */
export function PushDestination({
    pushes,
    here,
    canManage,
}: {
    pushes: GitHubShowPageProps['pushes'];
    here: string;
    canManage: boolean;
}) {
    const [asking, setAsking] = useState(false);
    const [busy, setBusy] = useState(false);
    if (pushes?.state !== 'elsewhere') return null;

    const { address, app_id } = pushes;
    // Sokmo never asks GitHub to send pushes without encryption.
    const canMove = canManage && here.startsWith('https://');
    function move() {
        setBusy(true);
        router.patch(
            '/github/webhook',
            { app_id, from: address },
            {
                preserveState: false,
                onFinish: () => {
                    setBusy(false);
                    setAsking(false);
                },
            },
        );
    }

    return (
        <>
            <Banner
                tone="warning"
                role="status"
                title="GitHub sends pushes to another address"
                actions={
                    canMove && (
                        <Button aria-haspopup="dialog" onClick={() => setAsking(true)}>
                            Send pushes here
                        </Button>
                    )
                }
            >
                <p>
                    They go to <bdi>{panelOf(address)}</bdi>. This panel, <bdi>{panelOf(here)}</bdi>, does not hear
                    about them, so a push deploys nothing here.
                </p>
                <p>Leave this as it is when you only test a backup.</p>
            </Banner>
            <Dialog
                size="md"
                open={asking && canMove}
                onClose={() => setAsking(false)}
                locked={busy}
                title="Send pushes to this panel?"
                description={
                    <span className="[overflow-wrap:anywhere]">
                        GitHub will stop sending pushes to <bdi>{panelOf(address)}</bdi> and send them to{' '}
                        <bdi>{panelOf(here)}</bdi>. This affects every repository connected to this app.
                    </span>
                }
            >
                <ActionBar cancel={() => setAsking(false)} busy={busy} focusCancel>
                    <Button loading={busy} loadingText="Moving pushes" onClick={move}>
                        Move pushes
                    </Button>
                </ActionBar>
            </Dialog>
        </>
    );
}
