import { router, useHttp } from '@inertiajs/react';
import { useState, type ReactNode } from 'react';

import { Context, FormLayout } from '@/layouts/FormLayout';
import { cn } from '@/lib/cn';
import { price } from '@/lib/droplets';
import { handoff, type InstallCommand } from '@/lib/installCommand';
import type { DropletDetail, ServerDetail } from '@/types/models';

import { ActionBar } from './ActionBar';
import { Button } from './Button';
import { Card, CardHeader } from './Card';
import { Dialog } from './Dialog';
import { DigitalOceanToken } from './DigitalOceanToken';
import { Banner, FormAlert } from './FormAlert';
import { SetupBar } from './ServerRack';
import { StepChecklist, type ChecklistItem } from './Steps';
import { ServerAddress } from './ServerAddress';
import { SimilarDroplet, type Again } from './SimilarDroplet';

const stepOf = { queued: 0, checking: 0, asking: 0, created: 1, active: 2 };

/** The three steps before a droplet is a server like any other. */
export function dropletSteps(droplet: DropletDetail, connected = false): ChecklistItem[] {
    const failed = droplet.state === 'failed';
    let current = droplet.created || droplet.problem === 'gone' ? 1 : 0;
    if (connected) current = 3;
    else if (droplet.state !== 'failed') current = stepOf[droplet.state];
    const labels = [
        droplet.state === 'checking' ? 'Look for the droplet from the last try' : 'Create the droplet',
        'Start the droplet',
        'Check the droplet',
    ];
    return labels.map((label, index) => ({
        key: `droplet-${index}`,
        label,
        check: connected,
        state: index < current ? 'ok' : index > current ? 'pending' : failed ? 'failed' : 'running',
    }));
}

/** A server whose droplet is on its way, or did not make it. */
export function DropletProgress({
    server,
    droplet,
    setup,
    canManage,
    onCommand,
    remove,
}: {
    server: ServerDetail;
    droplet: DropletDetail;
    /** The provisioning steps that follow. */
    setup: ChecklistItem[];
    canManage: boolean;
    onCommand: () => void;
    remove: ReactNode;
}) {
    const [busy, setBusy] = useState<Again | null>(null);
    const [error, setError] = useState('');
    const [replacing, setReplacing] = useState(false);
    const [saving, setSaving] = useState(false);
    const renew = useHttp<Record<string, never>, InstallCommand>({});
    const failed = droplet.state === 'failed';
    const items = [...dropletSteps(droplet), ...setup];
    const done = items.findIndex((item) => item.state !== 'ok');
    // Sokmo can only offer other settings while there is surely no droplet to pay for.
    const canChange = failed && !droplet.may_still_run;
    const changes = droplet.problem === 'size' || droplet.problem === 'refused';
    const { similar } = droplet;

    function retry(again: Again) {
        setError('');
        router.post(`/servers/${server.id}/droplet`, again, {
            preserveScroll: true,
            onStart: () => setBusy(again),
            onFinish: () => setBusy(null),
            onError: (errors) => setError(Object.values(errors)[0] ?? 'Couldn’t try again. Reload the page.'),
        });
    }

    async function command() {
        setError('');
        try {
            const next = await renew.post(`/servers/${server.id}/connect`);
            handoff(next);
            router.reload({ only: ['server'], onSuccess: onCommand });
        } catch {
            setError('Couldn’t get a command. Reload the page and try again.');
        }
    }

    const other = (
        <Button href={`/servers/create/digitalocean?replaces=${server.id}`} variant={changes ? 'primary' : 'default'}>
            Change settings
        </Button>
    );
    const open = (
        <Button external newTab href={droplet.url} variant="default">
            Open DigitalOcean
        </Button>
    );

    return (
        <FormLayout
            aside={
                <Context icon="server" title="Droplet">
                    <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1.5">
                        <dt>Region</dt>
                        <dd className="text-fg-2">{droplet.region}</dd>
                        <dt>Size</dt>
                        <dd className="font-mono text-[11.5px] text-fg-2">{droplet.size}</dd>
                        <dt>Price</dt>
                        <dd className="text-fg-2">{price(droplet.price_monthly)} a month</dd>
                        {droplet.ip_address && (
                            <>
                                <dt>Address</dt>
                                <dd className="text-[11.5px] text-fg-2">
                                    <ServerAddress ip={droplet.ip_address} />
                                </dd>
                            </>
                        )}
                        <dt>Tag</dt>
                        <dd className="font-mono text-[11.5px] text-fg-2 select-all">{droplet.tag}</dd>
                    </dl>
                    <p className="border-t border-line pt-3">
                        {canChange
                            ? 'There is no droplet, so DigitalOcean bills nothing.'
                            : `${failed && !droplet.created ? 'If there is a droplet, DigitalOcean' : 'DigitalOcean'} bills you until you delete it there. Removing the server here does not delete it.`}
                    </p>
                </Context>
            }
        >
            <Card as="section" aria-labelledby="droplet-title" className={cn(failed && 'border-danger-line')}>
                <CardHeader
                    id="droplet-title"
                    icon="server"
                    title={
                        failed
                            ? droplet.created
                                ? 'Sokmo lost sight of the droplet'
                                : 'The droplet is not ready'
                            : 'Creating your server'
                    }
                    actions={
                        <span className="num text-[11.5px] text-fg-muted">
                            {done}/{items.length} steps
                        </span>
                    }
                />
                <div className="flex flex-col gap-3 px-4 pb-3">
                    {!failed && !droplet.stalled && (
                        <p className="max-w-[80ch] text-[12.5px] leading-relaxed text-fg-muted">
                            This takes a few minutes. You can leave this page.
                        </p>
                    )}
                    <SetupBar total={items.length} done={done} failed={failed} />
                    {failed && <FormAlert messages={[droplet.message]} />}
                    {failed && droplet.detail && (
                        <p className="text-[12.5px] text-fg-muted">
                            DigitalOcean says: <q className="text-fg-2">{droplet.detail}</q>
                        </p>
                    )}
                    {droplet.stalled && (
                        <Banner
                            tone="warning"
                            role="status"
                            title={
                                droplet.state === 'active'
                                    ? 'The droplet runs, but it has not connected'
                                    : 'DigitalOcean needs longer than usual'
                            }
                        >
                            {droplet.state === 'active'
                                ? 'Get a new command and run it in the droplet’s console at DigitalOcean. Nothing new is created or billed.'
                                : 'Check the droplet at DigitalOcean. Sokmo keeps watching it.'}
                        </Banner>
                    )}
                </div>
                <div aria-live="polite" className="border-t border-line">
                    <StepChecklist items={items} />
                </div>
                {canManage && (failed || droplet.stalled) && (
                    <div className="grid gap-3 border-t border-line px-4 py-3.5">
                        <FormAlert title="That didn’t work" messages={[error]} />
                        <ActionBar className="flex-wrap!">
                            {(droplet.may_still_run || droplet.problem === 'limit') && open}
                            {canChange && !droplet.scopes && other}
                            {failed && droplet.scopes && (
                                <Button onClick={() => setReplacing(true)}>
                                    {droplet.problem === 'no_account' ? 'Connect DigitalOcean' : 'Replace token'}
                                </Button>
                            )}
                            {failed && similar !== null && (
                                <SimilarDroplet droplet={similar} busy={busy} answer={retry} />
                            )}
                            {failed && similar === null && (
                                <Button
                                    variant={changes || droplet.scopes ? 'default' : 'primary'}
                                    loading={busy !== null}
                                    loadingText="Trying"
                                    onClick={() => retry({})}
                                >
                                    Try again
                                </Button>
                            )}
                            {!failed && droplet.state === 'active' && (
                                <Button loading={renew.processing} onClick={command}>
                                    Get a new command
                                </Button>
                            )}
                        </ActionBar>
                    </div>
                )}
                {canManage && (failed || droplet.stalled) && (
                    <div className="border-t border-line px-4 py-3.5">{remove}</div>
                )}
            </Card>
            {droplet.scopes && (
                <Dialog
                    open={replacing}
                    onClose={() => setReplacing(false)}
                    locked={saving}
                    className="w-[min(600px,calc(100vw-2rem))]"
                    title="Save a new DigitalOcean token"
                    description="Use a token of the same DigitalOcean account. Then try again."
                >
                    <DigitalOceanToken
                        scopes={droplet.scopes}
                        label="Save token"
                        cancel={() => setReplacing(false)}
                        onDone={() => setReplacing(false)}
                        onBusy={setSaving}
                    />
                </Dialog>
            )}
        </FormLayout>
    );
}
