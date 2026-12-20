import { router } from '@inertiajs/react';
import { useEffect, useState } from 'react';
import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { formatDateTime } from '@/lib/format';
import { Banner, FormAlert } from '@/components/FormAlert';
import { panelConnected, panelUnavailable } from '@/lib/panelConnection';

interface Plan {
    site: string;
    server: string;
    branch: string;
    sha: string;
    message: string;
    rolled_back_at: string | null;
    failed_at: string | null;
    redeploy: boolean;
    live_sha: string | null;
}

const eventName = 'sokmo:preview-deploy';

export function previewDeploy(id: string, sha?: string) {
    window.dispatchEvent(new CustomEvent(eventName, { detail: { id, sha } }));
}

export function DeployDialog() {
    const [target, setTarget] = useState<{ id: string; sha?: string } | null>(null);
    const [plan, setPlan] = useState<Plan | null>(null);
    const [error, setError] = useState('');
    const [busy, setBusy] = useState(false);
    useEffect(() => {
        function open(event: Event) {
            setTarget((event as CustomEvent).detail);
            setPlan(null);
            setError('');
        }
        window.addEventListener(eventName, open);
        return () => window.removeEventListener(eventName, open);
    }, []);
    useEffect(() => {
        if (!target) return;
        const controller = new AbortController();
        async function load({ id, sha }: NonNullable<typeof target>) {
            try {
                const response = await fetch(`/sites/${id}/deploy${sha ? `?sha=${encodeURIComponent(sha)}` : ''}`, {
                    signal: controller.signal,
                    cache: 'no-store',
                    headers: { Accept: 'application/json' },
                });
                if (response.status === 403 || response.status === 404) {
                    setError('This release is unavailable or you no longer have deploy access.');
                    return;
                }
                if (!response.ok || !response.headers.get('content-type')?.includes('application/json'))
                    throw new Error();
                const data: Plan | { error: string } = await response.json();
                if (controller.signal.aborted) return;
                panelConnected();
                if ('error' in data) setError(data.error);
                else if (/^[0-9a-f]{40}$/.test(data.sha)) setPlan(data);
                else setError('This build has no full commit SHA.');
            } catch {
                if (!controller.signal.aborted) {
                    setTarget(null);
                    panelUnavailable(() => previewDeploy(id, sha));
                }
            }
        }
        void load(target);
        return () => controller.abort();
    }, [target]);
    const close = () => setTarget(null);
    function confirm() {
        if (!target || !plan || busy) return;
        setBusy(true);
        router.post(
            `/sites/${target.id}/deploy`,
            { sha: plan.sha, live_sha: plan.live_sha },
            {
                onSuccess: close,
                onError: (errors) => {
                    setError(Object.values(errors)[0] ?? 'Review the build and try again.');
                    setPlan(null);
                },
                onNetworkError: close,
                onHttpException: close,
                onFinish: () => setBusy(false),
            },
        );
    }
    return (
        <Dialog
            open={Boolean(target)}
            locked={busy}
            onClose={close}
            title={plan ? `Deploy ${plan.site}?` : 'Review deploy'}
        >
            {plan ? (
                <div className="grid gap-2 text-ui [overflow-wrap:anywhere]">
                    <p>
                        {plan.server} · <code>{plan.branch}</code>
                    </p>
                    <p className="font-medium whitespace-pre-wrap">{plan.message || 'Commit message unavailable'}</p>
                    {plan.rolled_back_at ? (
                        <Banner tone="warning">
                            This commit failed its health check on {formatDateTime(plan.rolled_back_at)} and was rolled
                            back
                        </Banner>
                    ) : (
                        plan.failed_at && (
                            <Banner tone="warning">
                                This commit failed to deploy on {formatDateTime(plan.failed_at)}.
                            </Banner>
                        )
                    )}
                    <code className="select-all rounded-md bg-sunken p-2 text-xs">{plan.sha}</code>
                    <p>
                        {plan.redeploy
                            ? 'This redeploys the live commit.'
                            : plan.live_sha
                              ? 'This replaces the live commit.'
                              : 'This is the first deploy.'}
                    </p>
                    <p className="text-fg-muted">Sokmo switches releases before checking health.</p>
                </div>
            ) : (
                !error && <p role="status">Checking the build…</p>
            )}
            <FormAlert messages={[error]} />
            <div className="flex justify-end gap-2">
                <Button data-autofocus variant="default" disabled={busy} onClick={close}>
                    Cancel
                </Button>
                <Button icon="rocket" disabled={!plan} loading={busy} onClick={confirm}>
                    {plan?.redeploy ? 'Redeploy' : 'Deploy now'}
                </Button>
            </div>
        </Dialog>
    );
}
