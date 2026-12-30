import { Commit } from '@/components/Commit';
import { panelJson, responseStatus } from '@/lib/panelHttp';
import { ActionBar } from '@/components/ActionBar';
import { router } from '@inertiajs/react';
import { useEffect, useState } from 'react';
import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { MissingBuild } from '@/components/FirstBuild';
import { Banner, FormAlert } from '@/components/FormAlert';
import { Skeleton } from '@/components/Skeleton';
import { Time } from '@/components/Time';
import { deployCheck } from '@/lib/findings';
import { stepName } from '@/lib/status';
import type { BuildsOn } from '@/types/models';
import { panelConnected, panelUnavailable } from '@/lib/panelConnection';

import { DomainAway } from './DomainAway';

interface Plan {
    name: string;
    site: string;
    health_path: string;
    server: string;
    branch: string;
    repository?: string;
    sha: string;
    message: string;
    rolled_back_at: string | null;
    failed_at: string | null;
    /** Where that deploy stopped. */
    failed_step: { key: string; label: string } | null;
    redeploy: boolean;
    /** Its server builds the live commit again. */
    rebuild?: boolean;
    live_sha: string | null;
    release_id: number | null;
    live_id: number | null;
    artifact_id: number | null;
    repeated: boolean;
    release_unknown: boolean;
    builds_on?: BuildsOn;
    /** The release has to answer on its server before visitors get it. */
    tries_first: boolean;
}

function releaseSummary(plan: Plan): string {
    if (plan.redeploy) return 'This redeploys the live release.';
    if (plan.rebuild) return 'This builds the live commit again, into a new release.';
    if (plan.live_sha) return 'This replaces the live release.';
    if (plan.release_unknown) return 'The live release is unknown. Check the server before deploying.';
    return 'This is the first deploy. An app that you move here needs its old APP_KEY first. Other keys can wait.';
}

/** What happens before visitors get the release. A small server has no room for the trial. */
function beforeTheSwitch(plan: Plan): string {
    const check = plan.live_sha || plan.release_unknown ? undefined : deployCheck(plan.health_path);
    const after = check ? ` ${check}` : '';
    if (plan.builds_on !== 'server') {
        return plan.tries_first
            ? `Sokmo tries the release first, if the server has room for that.${after}`
            : (check ?? 'Sokmo switches releases before checking health.');
    }
    const visitors = plan.live_sha ? ' Visitors stay on the live release until then.' : '';
    const trial = plan.tries_first ? ' Then Sokmo tries the release, if the server has room for that.' : '';
    return `${plan.server} builds it first.${visitors}${trial}${after}`;
}

const eventName = 'sokmo:preview-deploy';

export function previewDeploy(id: string, sha?: string, releaseId?: number) {
    window.dispatchEvent(new CustomEvent(eventName, { detail: { id, sha, releaseId } }));
}

export function DeployDialog() {
    const [target, setTarget] = useState<{ id: string; sha?: string; releaseId?: number } | null>(null);
    // The domain is looked up again each time the dialog opens, and its answer stays while it closes.
    const [asked, setAsked] = useState({ site: '', times: 0 });
    const [plan, setPlan] = useState<Plan | null>(null);
    const [error, setError] = useState('');
    /** GitHub has no build of the branch, so the dialog shows what is missing there. */
    const [noBuild, setNoBuild] = useState<{ canManage: boolean } | null>(null);
    const [busy, setBusy] = useState(false);
    useEffect(() => {
        function open(event: Event) {
            const { detail } = event as CustomEvent<NonNullable<typeof target>>;
            setTarget(detail);
            setAsked(({ times }) => ({ site: detail.id, times: times + 1 }));
            setPlan(null);
            setError('');
            setNoBuild(null);
        }
        window.addEventListener(eventName, open);
        return () => window.removeEventListener(eventName, open);
    }, []);
    useEffect(() => {
        if (!target) return;
        const controller = new AbortController();
        async function load({ id, sha, releaseId }: NonNullable<typeof target>) {
            try {
                const query = new URLSearchParams();
                if (sha) query.set('sha', sha);
                if (releaseId) query.set('release_id', String(releaseId));
                const data = await panelJson<Plan | { error: string; no_build?: boolean; can_manage?: boolean }>({
                    method: 'get',
                    url: `/sites/${id}/deploy${query.size ? `?${query}` : ''}`,
                    signal: controller.signal,
                });
                if (controller.signal.aborted) return;
                panelConnected();
                if ('error' in data) {
                    setError(data.error);
                    setNoBuild(data.no_build ? { canManage: Boolean(data.can_manage) } : null);
                } else if (/^[0-9a-f]{40}$/.test(data.sha)) setPlan(data);
                else setError('This build has no full commit SHA.');
            } catch (error) {
                if (controller.signal.aborted) return;
                const status = responseStatus(error);
                if (status === 403 || status === 404) {
                    setError('This release is unavailable or you no longer have deploy access.');
                } else if (status && (status < 502 || status > 504)) {
                    setError('Couldn’t load the deployment preview. Refresh the page and try again.');
                } else {
                    setTarget(null);
                    panelUnavailable(() => previewDeploy(id, sha, releaseId));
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
            {
                sha: plan.sha,
                live_sha: plan.live_sha,
                release_id: plan.release_id,
                live_id: plan.live_id,
                artifact_id: plan.artifact_id,
                // Then an old commit is fine, also one that the branch has no more.
                chosen: Boolean(target.sha || target.releaseId),
                branch: plan.branch,
                builds_on: plan.builds_on,
            },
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
            description={plan?.site ?? (!error && <Skeleton className="w-32" />)}
            locked={busy}
            onClose={close}
            title={plan ? `Deploy ${plan.name}?` : 'Review deploy'}
        >
            {plan ? (
                <div className="grid gap-3 text-ui [overflow-wrap:anywhere]">
                    {/* The commit, as a card: its message, then short SHA, branch and server. */}
                    <div className="rounded-md border border-line bg-sunken px-3 py-2.5">
                        <p className="font-medium whitespace-pre-wrap">
                            {plan.message || 'Commit message unavailable'}
                        </p>
                        <p className="mt-1 flex flex-wrap items-center gap-x-1.5 font-mono text-[11.5px] text-fg-muted">
                            <code className="text-fg-2">
                                <Commit repo={plan.repository} sha={plan.sha} />
                                {plan.repeated && ` #${plan.release_id}`}
                            </code>
                            <span aria-hidden="true">·</span>
                            <span>{plan.branch}</span>
                            <span aria-hidden="true">·</span>
                            <span>{plan.server}</span>
                        </p>
                    </div>
                    {plan.rolled_back_at ? (
                        <Banner tone="warning">
                            This commit failed its health check on <Time at={plan.rolled_back_at} mode="datetime" /> and
                            was rolled back
                        </Banner>
                    ) : (
                        plan.failed_at && (
                            <Banner tone="warning">
                                This commit failed{plan.failed_step && ` at “${stepName(plan.failed_step)}”`} on{' '}
                                <Time at={plan.failed_at} mode="datetime" />.
                            </Banner>
                        )
                    )}
                    <p className="text-fg-muted">
                        {releaseSummary(plan)} {beforeTheSwitch(plan)}
                    </p>
                </div>
            ) : (
                !error && (
                    <div role="status" className="grid gap-3 text-ui">
                        <span className="sr-only">Checking the build…</span>
                        <div className="rounded-md border border-line bg-sunken px-3 py-2.5">
                            <p>
                                <Skeleton className="w-3/5" />
                            </p>
                            <p className="mt-1 font-mono text-[11.5px]">
                                <Skeleton className="w-2/5" />
                            </p>
                        </div>
                        <p>
                            <Skeleton className="w-full" />
                            <Skeleton className="w-1/3" />
                        </p>
                    </div>
                )
            )}
            {asked.site && <DomainAway key={asked.times} site={asked.site} shown={plan !== null} />}
            <FormAlert messages={[error]} />
            {target && noBuild && (
                <MissingBuild site={target.id} {...noBuild} review={() => previewDeploy(target.id)} />
            )}
            <ActionBar cancel={close} busy={busy} focusCancel>
                <Button icon="rocket" disabled={!plan} loading={busy} onClick={confirm}>
                    {plan?.redeploy ? 'Redeploy' : 'Deploy now'}
                </Button>
            </ActionBar>
        </Dialog>
    );
}
