import { Link, router, useForm, usePage } from '@inertiajs/react';
import { CircleX, Clock, Globe } from '@/components/icons';
import { useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react';

import { ConfirmButton } from '@/components/Actions';
import { StatusPill } from '@/components/Badge';
import { Banner as AlertBanner } from '@/components/Banner';
import { Bars, Heatmap, LineChart } from '@/components/charts';
import { DeploymentDiagnosis } from '@/components/deploy/DeploymentDiagnosis';
import { StepTimeline } from '@/components/deploy/StepTimeline';
import { RuntimeChip } from '@/components/icons/Chips';
import { Kpi } from '@/components/Kpi';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Field, TextInput } from '@/components/Field';
import { Dialog } from '@/components/Dialog';
import { Ident } from '@/components/Ident';
import { Time } from '@/components/Time';
import { EmptyState } from '@/components/EmptyState';
import { Banner, FormAlert } from '@/components/FormAlert';
import { PageHeader } from '@/components/PageHeader';
import { Spinner } from '@/components/Spinner';
import { SiteSettingsFields, type SiteSettingsValue } from '@/components/SiteSettingsFields';
import { StatusMark } from '@/components/StatusLed';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { useHotkey } from '@/hooks/useHotkeys';
import { useLivePoll } from '@/hooks/useLivePoll';
import { useUrlState } from '@/hooks/useUrlState';
import { formatDuration, plural, shortSha } from '@/lib/format';
import { ariaKeys, withShortcut } from '@/lib/hotkeys';
import { isHostKeyMismatch } from '@/lib/hostKey';
import { deploymentStatus, lookFor, processStatus, siteStatus, type IconName } from '@/lib/status';
import { releaseState } from '@/components/Release';
import { SshAccessCard } from '@/components/SshAccessCard';
import { cn } from '@/lib/cn';
import type {
    Daemon,
    DeploymentRow,
    DeploymentTrigger,
    HealthCheck,
    RestartableDaemon,
    SiteDetail,
} from '@/types/models';
import type { SiteShowPageProps } from '@/types/pages';

const triggerLook: Record<DeploymentTrigger, { icon: IconName; label: string }> = {
    push: { icon: 'deploy', label: 'push' },
    manual: { icon: 'team', label: 'by hand' },
    mcp: { icon: 'agent', label: 'over MCP' },
};

function daemonLook(daemon: Daemon) {
    return lookFor(processStatus, daemon.status.toLowerCase());
}

const daemonLabel: Record<Daemon['kind'], string> = {
    web: 'Web server',
    worker: 'Queue worker',
    scheduler: 'Scheduler (timer)',
};

/** Errors the deploy and rollback actions can come back with. */
const actionErrorKeys = ['deploy', 'sha', 'release_id'] as const;

const restartable = (kind: Daemon['kind']): kind is RestartableDaemon => kind === 'web' || kind === 'worker';

/** Inline code in running text. */
const code = 'rounded-sm bg-hover px-1 py-px font-mono text-meta text-fg';

/** `shop-example-com-worker@.service` → `…-worker@1.service` up to `@count`. */
function workerInstances(unit: string, count: number): string[] {
    return unit.includes('@.') ? Array.from({ length: count }, (_, i) => unit.replace('@.', `@${i + 1}.`)) : [unit];
}

export default function SitesShow({
    site,
    deployments,
    daemons,
    pulse,
    releases_kept,
    can_manage,
    can_deploy,
    uptime_days,
    latest_steps,
    ssh_access,
}: SiteShowPageProps) {
    // Missing means allowed: older backends don't send them.
    const canManage = can_manage !== false;
    const canDeploy = can_deploy !== false;
    const paletteSites = usePage().props.palette?.sites ?? [];
    const pageErrors = usePage().props.errors as Record<string, string | undefined> | undefined;
    const [busy, setBusy] = useState<'deploy' | 'rollback' | null>(null);
    const [actionErrors, setActionErrors] = useState<Record<string, string | undefined>>({});
    const [settingUp, setSettingUp] = useState(false);
    const [setupError, setSetupError] = useState<string | null>(null);
    const [restarting, setRestarting] = useState<RestartableDaemon | null>(null);
    const [restartError, setRestartError] = useState<string | null>(null);
    const deploying =
        site.status === 'deploying' || deployments.some((d) => d.status === 'running' || d.status === 'queued');
    const setupStatus = site.setup_status ?? 'ok';
    const setupBusy = setupStatus === 'running' || setupStatus === 'pending';

    // Everything a deploy changes: the step list and the kept releases too, and the top bar's
    // fleet summary, so nothing on the page is left showing the deploy as running.
    useLivePoll(deploying || setupBusy, 3000, [
        'site',
        'deployments',
        'daemons',
        'pulse',
        'latest_steps',
        'releases_kept',
        'fleet',
    ]);

    function runSetup() {
        router.post(
            `/sites/${site.id}/setup`,
            {},
            {
                preserveScroll: true,
                onStart: () => {
                    setSettingUp(true);
                    setSetupError(null);
                },
                onError: (errors) => setSetupError(Object.values(errors)[0] ?? 'Couldn’t start the setup.'),
                onFinish: () => setSettingUp(false),
            },
        );
    }

    function restart(daemon: RestartableDaemon) {
        router.post(
            `/sites/${site.id}/restart`,
            { daemon },
            {
                preserveScroll: true,
                onStart: () => {
                    setRestarting(daemon);
                    setRestartError(null);
                },
                onError: (errors) =>
                    setRestartError(errors.daemon ?? Object.values(errors)[0] ?? 'Couldn’t restart it.'),
                onFinish: () => setRestarting(null),
            },
        );
    }

    function post(action: 'deploy' | 'rollback') {
        router.post(
            `/sites/${site.id}/${action}`,
            {},
            {
                preserveScroll: true,
                onStart: () => {
                    setBusy(action);
                    setActionErrors({});
                },
                onError: (errors) => setActionErrors(errors),
                onFinish: () => setBusy(null),
            },
        );
    }

    const actionMessages = actionErrorKeys.map((key) => actionErrors[key] ?? pageErrors?.[key]);

    const [tab, setTab] = useUrlState('tab', 'overview');
    const [rollbackSignal, setRollbackSignal] = useState(0);
    const [restartSignal, setRestartSignal] = useState(0);
    const [confirmDeploy, setConfirmDeploy] = useState(false);
    const latest = deployments[0];

    // ⌘K hands over here: `?confirm=rollback`, `?confirm=restart-worker` open the confirm,
    // `?open=latest` goes on to the last deploy. The parameter is dropped once used.
    useEffect(() => {
        const url = new URL(window.location.href);
        const confirm = url.searchParams.get('confirm');
        const open = url.searchParams.get('open');
        if (!confirm && !open) {
            return;
        }
        url.searchParams.delete('confirm');
        url.searchParams.delete('open');
        window.history.replaceState(window.history.state, '', `${url.pathname}${url.search}${url.hash}`);
        if (open === 'latest' && latest) {
            router.visit(`/deployments/${latest.id}`, { replace: true });
        } else if (confirm === 'rollback' && canDeploy) {
            setRollbackSignal((n) => n + 1);
        } else if (confirm === 'restart-worker' && canDeploy) {
            setTab('overview');
            setRestartSignal((n) => n + 1);
        }
        // Read once, when the page opens.
    }, []);

    useHotkey('d', () => setConfirmDeploy(true), {
        description: 'Deploy now',
        group: 'This site',
        enabled: canDeploy && !deploying && busy === null,
    });
    useHotkey('r', () => setRollbackSignal((n) => n + 1), {
        description: 'Roll back',
        group: 'This site',
        enabled: canDeploy && !deploying && busy === null,
    });
    useHotkey('e', () => router.visit(`/sites/${site.id}/environment`), {
        description: 'Environment',
        group: 'This site',
    });
    useHotkey('l', () => latest && router.visit(`/deployments/${latest.id}`), {
        description: 'Latest deploy’s log',
        group: 'This site',
        enabled: Boolean(latest),
    });

    const siteLook = lookFor(siteStatus, site.status);
    const lastCheck = pulse[pulse.length - 1];
    const liveDeploy = deployments.find((d) => d.status === 'succeeded' && d.sha === site.release_sha);

    return (
        <>
            <PageHeader
                crumbs={[
                    { label: 'Sites', href: '/sites' },
                    {
                        label: site.domain,
                        switcher:
                            paletteSites.length > 1
                                ? {
                                      label: 'Switch to another site',
                                      placeholder: 'Find a site',
                                      items: paletteSites.map((other) => ({
                                          label: other.domain,
                                          href: `/sites/${other.id}`,
                                          tone: lookFor(siteStatus, other.status).tone,
                                          current: other.id === site.id,
                                      })),
                                  }
                                : undefined,
                    },
                ]}
                title={
                    <span className="flex min-w-0 items-center gap-3.5">
                        <span
                            aria-hidden="true"
                            className="grid size-[42px] shrink-0 place-items-center rounded-[9px] border border-line-strong/70 bg-subtle text-fg-2 max-sm:hidden"
                        >
                            <Globe size={16} />
                        </span>
                        <span className="min-w-0 [overflow-wrap:anywhere]">{site.domain}</span>
                    </span>
                }
                badge={
                    <StatusPill tone={siteLook.tone}>
                        {siteLook.label}
                        {lastCheck && site.status === 'up' ? ` · ${lastCheck.status_code}` : ''}
                    </StatusPill>
                }
                description={
                    <span className="flex flex-wrap items-center gap-x-3.5 gap-y-1 font-mono text-[11.5px] text-fg-muted sm:pl-14">
                        <RuntimeChip runtime={site.runtime} className="text-[11.5px]" />
                        {site.server_name && (
                            <span className="inline-flex items-center gap-1.5">
                                {site.server_id ? (
                                    <Link
                                        href={`/servers/${site.server_id}`}
                                        className="text-fg-2 hover:text-accent-fg hover:underline"
                                    >
                                        {site.server_name}
                                    </Link>
                                ) : (
                                    <span className="text-fg-2">{site.server_name}</span>
                                )}
                                {site.server_ip && (
                                    <Ident kind="ip" value={site.server_ip} ssh className="text-fg-muted" />
                                )}
                            </span>
                        )}
                        {site.release_sha && (
                            <span className="inline-flex items-center gap-1.5">
                                serving
                                <Ident
                                    kind="sha"
                                    value={site.release_sha}
                                    repo={site.repository}
                                    href={liveDeploymentHref(deployments, site.release_sha)}
                                    className="text-fg"
                                />
                            </span>
                        )}
                        {site.repository && (
                            <span className="min-w-0 [overflow-wrap:anywhere]">
                                {site.repository}
                                {site.branch ? `@${site.branch}` : ''}
                            </span>
                        )}
                        {site.port && <span>port {site.port}</span>}
                    </span>
                }
                actionsClassName={
                    canDeploy
                        ? 'max-sm:fixed max-sm:inset-x-0 max-sm:bottom-0 max-sm:z-30 max-sm:grid max-sm:grid-cols-2 max-sm:border-t max-sm:border-line max-sm:bg-(--s-topbar) max-sm:backdrop-blur-md max-sm:px-4 max-sm:pt-2 max-sm:pb-[max(0.5rem,env(safe-area-inset-bottom))]'
                        : undefined
                }
                actions={
                    <>
                        {canDeploy && (
                            <>
                                <ConfirmButton
                                    icon="rollback"
                                    question={`Roll ${site.domain} back?`}
                                    description={
                                        <RollbackPreview deployments={deployments} liveSha={site.release_sha} />
                                    }
                                    confirmLabel="Roll back"
                                    busyLabel="Rolling back…"
                                    onConfirm={() => post('rollback')}
                                    busy={busy === 'rollback'}
                                    disabled={deploying || (busy !== null && busy !== 'rollback')}
                                    shortcut="r"
                                    openSignal={rollbackSignal}
                                    dialogClassName="w-[min(520px,calc(100vw-2rem))]"
                                >
                                    Roll back
                                </ConfirmButton>
                                <Button
                                    icon="rocket"
                                    title={withShortcut('Deploy now', 'd')}
                                    aria-keyshortcuts={ariaKeys('d')}
                                    onClick={() => post('deploy')}
                                    loading={busy === 'deploy' || deploying}
                                    loadingText="Deploying…"
                                    disabled={busy !== null}
                                    className="max-sm:order-last"
                                >
                                    Deploy now
                                </Button>
                            </>
                        )}
                    </>
                }
            />

            {!canDeploy && (
                <Banner tone="info">
                    You can look around, but your role can’t deploy, roll back or restart this site. Ask an owner or
                    admin for deploy rights.
                </Banner>
            )}

            <FormAlert title="Couldn’t do that" messages={actionMessages} />

            {latest &&
                latest.restored_healthy == null &&
                latest.cause == null &&
                (latest.status === 'rolled_back' || latest.status === 'failed') && (
                    <AlertBanner
                        tone={latest.status === 'failed' ? 'bad' : 'warn'}
                        title={`${shortSha(latest.sha)} was ${latest.status === 'failed' ? 'not shipped' : 'rolled back'}.`}
                        meta={
                            <>
                                {byWhom(latest.trigger, latest.actor)} · <Time at={latest.created_at} />
                                {site.release_sha &&
                                    site.status === 'up' &&
                                    ` · ${shortSha(site.release_sha)} is serving`}
                            </>
                        }
                        actions={
                            <Button size="sm" variant="default" href={`/deployments/${latest.id}`} icon="logs">
                                See the deploy log
                            </Button>
                        }
                    >
                        <span className="text-fg-2">
                            {latest.status === 'failed'
                                ? 'Check the deploy log to see which step failed.'
                                : 'It failed its health check after the switch, so Sokmo put the last good release back.'}
                        </span>
                    </AlertBanner>
                )}

            {latest && latest_steps.length === 0 && (
                <DeploymentDiagnosis deployment={latest} serverId={site.server_id} showLog />
            )}

            {setupStatus !== 'ok' && (
                <SetupBanner
                    status={setupStatus}
                    error={site.setup_error}
                    serverName={site.server_name}
                    serverId={site.server_id}
                    busy={settingUp}
                    actionError={setupError ?? pageErrors?.setup}
                    onRetry={runSetup}
                    canManage={canManage}
                />
            )}

            <SiteTabs tab={tab} onTab={setTab} siteId={site.id} releases={deployments.length} />

            {tab === 'deployments' ? (
                <section aria-labelledby="deploys-title" className="flex flex-col">
                    <h2 id="deploys-title" className="sr-only">
                        Deployments
                    </h2>
                    {deployments.length === 0 ? (
                        <p className="text-body text-fg-muted">Nothing shipped yet.</p>
                    ) : (
                        <ReleaseLineage deployments={deployments} liveSha={site.release_sha} repo={site.repository} />
                    )}
                </section>
            ) : tab === 'settings' ? (
                <div className="max-w-3xl">
                    <SiteSettingsCard
                        site={site}
                        canManage={canManage}
                        workerUnit={daemons.find((daemon) => daemon.kind === 'worker')?.unit_name}
                    />
                    {ssh_access && <SshAccessCard siteId={site.id} access={ssh_access} canManage={canManage} />}
                </div>
            ) : (
                <>
                    <div className="grid grid-cols-1 items-stretch gap-3.5 lg:grid-cols-[minmax(0,1fr)_auto]">
                        <HealthStrip pulse={pulse} path={site.health_path ?? '/up'} tall={uptime_days.length > 0} />
                        {uptime_days.length > 0 && (
                            <Card as="section" aria-labelledby="uptime-title" className="px-4 pt-3.5 pb-3.5">
                                <div className="mb-3 flex flex-wrap items-baseline gap-x-2.5">
                                    <h2 id="uptime-title" className="text-title">
                                        Uptime
                                    </h2>
                                    <span className="text-[12px] text-fg-muted">{uptime_days.length} days</span>
                                </div>
                                <Heatmap
                                    days={uptime_days}
                                    label={`Daily uptime for the last ${uptime_days.length} days`}
                                />
                            </Card>
                        )}
                    </div>

                    <SiteKpis pulse={pulse} latest={latest} liveDeploy={liveDeploy} sha={site.release_sha} />

                    <div className="grid grid-cols-1 items-start gap-3.5 xl:grid-cols-[minmax(0,1fr)_400px]">
                        <div className="flex min-w-0 flex-col gap-3.5">
                            {latest_steps.length > 0 && latest && (
                                <Card as="section" aria-labelledby="last-deploy-title">
                                    <CardHeader
                                        id="last-deploy-title"
                                        title="Last deploy"
                                        icon="deploy"
                                        description={
                                            <span className="font-mono text-[11.5px]">
                                                {shortSha(latest.sha)} · {byWhom(latest.trigger, latest.actor)}
                                            </span>
                                        }
                                        actions={
                                            <StatusPill tone={lookFor(deploymentStatus, latest.status).tone}>
                                                {lookFor(deploymentStatus, latest.status).label}
                                            </StatusPill>
                                        }
                                    />
                                    <DeploymentDiagnosis deployment={latest} serverId={site.server_id} showLog />
                                    <StepTimeline steps={latest_steps} />
                                </Card>
                            )}
                            <section aria-labelledby="deploys-title">
                                {deployments.length === 0 ? (
                                    <>
                                        <h2 id="deploys-title" className="sr-only">
                                            Releases
                                        </h2>
                                        <EmptyState
                                            art="deploys"
                                            title="Nothing shipped yet"
                                            level="h3"
                                            action={
                                                canDeploy && (
                                                    <Button
                                                        icon="rocket"
                                                        onClick={() => post('deploy')}
                                                        loading={busy === 'deploy' || deploying}
                                                        loadingText="Deploying…"
                                                    >
                                                        Deploy now
                                                    </Button>
                                                )
                                            }
                                        >
                                            Push to <code className={code}>{site.branch ?? 'your branch'}</code> and the
                                            GitHub App starts a deploy
                                            {canDeploy ? ', or press Deploy now to ship the latest build.' : '.'}
                                        </EmptyState>
                                    </>
                                ) : (
                                    <Card>
                                        <CardHeader
                                            id="deploys-title"
                                            title="Releases"
                                            icon="release"
                                            description={
                                                typeof releases_kept === 'number' && releases_kept > 0
                                                    ? `keeps ${releases_kept}`
                                                    : undefined
                                            }
                                            actions={
                                                deployments.length > 5 ? (
                                                    <button
                                                        type="button"
                                                        onClick={() => setTab('deployments')}
                                                        className="rounded-sm text-accent-fg hover:underline"
                                                    >
                                                        All {plural(deployments.length, 'deploy')}
                                                    </button>
                                                ) : undefined
                                            }
                                        />
                                        <DeployDurations deployments={deployments} />
                                        <ReleaseLineage
                                            deployments={deployments.slice(0, 5)}
                                            liveSha={site.release_sha}
                                            repo={site.repository}
                                        />
                                    </Card>
                                )}
                            </section>
                        </div>

                        <div className="flex min-w-0 flex-col gap-3.5">
                            <Card as="section" aria-labelledby="daemons-title" className="flex flex-col">
                                <CardHeader
                                    id="daemons-title"
                                    title="Processes"
                                    icon="worker"
                                    description={
                                        daemons.length > 0
                                            ? `${daemons.filter((d) => daemonLook(d).tone === 'ok').length} running`
                                            : undefined
                                    }
                                />
                                {daemons.length === 0 ? (
                                    <p className="mx-4 mb-4 rounded-md border border-dashed border-line-strong/70 px-3 py-3 text-[12px] text-fg-subtle">
                                        The processes start on the first deploy.
                                    </p>
                                ) : (
                                    <ul className="flex flex-col px-2 pb-2">
                                        {daemons.map((daemon) => (
                                            <li
                                                key={daemon.unit_name}
                                                className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-3 gap-y-2 rounded-md px-2 py-[9px] transition-colors duration-[120ms] hover:bg-hover"
                                            >
                                                <div className="col-start-1 flex min-w-0 items-center gap-2.5">
                                                    <StatusMark
                                                        tone={daemonLook(daemon).tone}
                                                        label={daemonLook(daemon).label}
                                                    />
                                                    <span className="flex min-w-0 flex-auto flex-col gap-0.5">
                                                        <span className="font-mono text-[12.5px] font-medium">
                                                            {daemon.kind}
                                                            <span className="ml-1.5 font-sans text-[11.5px] font-normal text-fg-subtle">
                                                                {daemonLabel[daemon.kind] ?? ''}
                                                            </span>
                                                            {daemon.kind === 'worker' && (site.workers ?? 1) > 1 && (
                                                                <span className="num ml-1.5 text-[11px] font-normal text-fg-muted">
                                                                    ×{site.workers}
                                                                </span>
                                                            )}
                                                        </span>
                                                        <Ident
                                                            kind="unit"
                                                            value={daemon.unit_name}
                                                            className="font-mono text-[10.5px] text-fg-subtle"
                                                        />
                                                    </span>
                                                    <span
                                                        className={cn(
                                                            'shrink-0 font-mono text-[11px]',
                                                            daemonLook(daemon).tone === 'bad'
                                                                ? 'font-medium text-danger-fg'
                                                                : 'text-fg-muted',
                                                        )}
                                                    >
                                                        {daemonLook(daemon).label}
                                                    </span>
                                                </div>
                                                {daemon.kind === 'worker' && (
                                                    <div className="col-start-1">
                                                        <WorkerDetail daemon={daemon} site={site} />
                                                    </div>
                                                )}
                                                {canDeploy && restartable(daemon.kind) && (
                                                    <ConfirmButton
                                                        question={`Restart the ${(daemonLabel[daemon.kind] ?? daemon.kind).toLowerCase()}?`}
                                                        description={
                                                            <>
                                                                Sokmo restarts{' '}
                                                                <code className={code}>{daemon.unit_name}</code>, so it
                                                                reads the shared .env again.{' '}
                                                                {daemon.kind === 'web'
                                                                    ? 'Requests that arrive in the second it takes may fail.'
                                                                    : 'A job that is running now stops and goes back on the queue.'}
                                                            </>
                                                        }
                                                        confirmLabel="Restart"
                                                        busyLabel="Restarting…"
                                                        icon="restart"
                                                        onConfirm={() => restart(daemon.kind as RestartableDaemon)}
                                                        busy={restarting === daemon.kind}
                                                        disabled={
                                                            setupStatus !== 'ok' ||
                                                            (restarting !== null && restarting !== daemon.kind)
                                                        }
                                                        srLabel={daemon.unit_name}
                                                        openSignal={
                                                            daemon.kind === 'worker' ? restartSignal : undefined
                                                        }
                                                        className="col-start-2 row-start-1 h-[26px] px-2 text-[12px] pointer-coarse:h-9"
                                                    >
                                                        Restart
                                                    </ConfirmButton>
                                                )}
                                            </li>
                                        ))}
                                    </ul>
                                )}
                                {(setupStatus !== 'ok' && daemons.length > 0 && canDeploy) ||
                                restartError ||
                                pageErrors?.daemon ? (
                                    <div className="flex flex-col gap-2 border-t border-line-muted px-4 py-3">
                                        {setupStatus !== 'ok' && daemons.length > 0 && canDeploy && (
                                            <p className="text-xs text-fg-muted">
                                                Restart works once the site setup is done.
                                            </p>
                                        )}
                                        <FormAlert
                                            title="Restart failed"
                                            messages={[restartError, pageErrors?.daemon]}
                                        />
                                    </div>
                                ) : null}
                                {setupStatus === 'ok' && canManage && (
                                    <div className="flex flex-col gap-2 border-t border-line-muted px-4 pt-3 pb-1">
                                        <p className="text-xs leading-normal text-fg-muted">
                                            Changed the port, binary or health path? Write the units and Caddy block
                                            again.
                                        </p>
                                        <FormAlert messages={[setupError, pageErrors?.setup]} />
                                        <Button
                                            variant="default"
                                            size="sm"
                                            icon="settings"
                                            onClick={runSetup}
                                            loading={settingUp}
                                            loadingText="Starting…"
                                            className="self-start"
                                        >
                                            Run setup again
                                        </Button>
                                    </div>
                                )}
                            </Card>
                            <ResponseCard pulse={pulse} />
                        </div>
                    </div>
                </>
            )}

            <Dialog
                open={confirmDeploy}
                onClose={() => setConfirmDeploy(false)}
                title={`Deploy ${site.domain} now?`}
                description="Sokmo downloads the latest build of the branch, switches to it after its health check passes, and rolls back by itself if it doesn’t."
            >
                <div className="flex flex-wrap justify-end gap-2 pt-1">
                    <Button variant="default" onClick={() => setConfirmDeploy(false)}>
                        Cancel
                    </Button>
                    <Button
                        data-autofocus
                        icon="rocket"
                        onClick={() => {
                            setConfirmDeploy(false);
                            post('deploy');
                        }}
                    >
                        Deploy now
                    </Button>
                </div>
            </Dialog>
        </>
    );
}

/** Who started a deploy, in words. */
function byWhom(trigger: DeploymentTrigger, actor: string): string {
    const look = triggerLook[trigger];
    return look ? `${actor}, ${look.label}` : actor;
}

/** The deploy page of the release that serves now, when it is in the list. */
function liveDeploymentHref(deployments: DeploymentRow[], sha: string): string | undefined {
    const live = deployments.find((d) => d.status === 'succeeded' && d.sha === sha);
    return live ? `/deployments/${live.id}` : undefined;
}

type SiteTab = 'overview' | 'deployments' | 'settings';

/** Overview · Deployments · Environment · Settings. Environment is its own page; the rest stay here, in the URL. */
function SiteTabs({
    tab,
    onTab,
    siteId,
    releases,
}: {
    tab: string;
    onTab: (tab: SiteTab) => void;
    siteId: string;
    releases: number;
}) {
    const tabs: Array<{ value: SiteTab | 'environment'; label: string; count?: number; keys?: string }> = [
        { value: 'overview', label: 'Overview' },
        { value: 'deployments', label: 'Deployments', count: releases },
        { value: 'environment', label: 'Environment', keys: 'e' },
        { value: 'settings', label: 'Settings' },
    ];
    const current = tabs.some((t) => t.value === tab) ? tab : 'overview';
    const base =
        'relative -mb-px flex h-9 items-center gap-1.5 border-b-2 px-1 text-[12.5px] whitespace-nowrap transition-colors duration-[120ms]';
    return (
        <nav
            aria-label="Site sections"
            className="flex gap-5 overflow-x-auto border-b border-line [scrollbar-width:none]"
        >
            {tabs.map((t) =>
                t.value === 'environment' ? (
                    <Link
                        key={t.value}
                        href={`/sites/${siteId}/environment`}
                        title={withShortcut(t.label, 'e')}
                        className={cn(base, 'border-transparent text-fg-muted hover:text-fg')}
                    >
                        {t.label}
                    </Link>
                ) : (
                    <button
                        key={t.value}
                        type="button"
                        aria-current={current === t.value ? 'page' : undefined}
                        onClick={() => onTab(t.value as SiteTab)}
                        className={cn(
                            base,
                            current === t.value
                                ? 'border-accent-fg font-medium text-fg'
                                : 'border-transparent text-fg-muted hover:text-fg',
                        )}
                    >
                        {t.label}
                        {t.count !== undefined && t.count > 0 && (
                            <span className="num text-[11px] text-fg-subtle">{t.count}</span>
                        )}
                    </button>
                ),
            )}
        </nav>
    );
}

/** How long a release served: from its deploy to the next one's. */
function servedFor(from: string, until: string | undefined): string | null {
    if (!until) {
        return null;
    }
    const ms = new Date(until).getTime() - new Date(from).getTime();
    if (!Number.isFinite(ms) || ms <= 0) {
        return null;
    }
    const minutes = Math.round(ms / 60000);
    if (minutes < 60) {
        return plural(Math.max(minutes, 1), 'minute');
    }
    const hours = Math.round(minutes / 60);
    return hours < 48 ? plural(hours, 'hour') : plural(Math.round(hours / 24), 'day');
}

/**
 * What a rollback changes, before it changes: the release serving now, and
 * the one that will serve (the newest earlier release that shipped), with
 * how long it was live. Migrations are not undone, so it says so.
 */
function RollbackPreview({ deployments, liveSha }: { deployments: DeploymentRow[]; liveSha?: string | null }) {
    const liveIndex = deployments.findIndex((d) => d.status === 'succeeded' && d.sha === liveSha);
    const live = liveIndex >= 0 ? deployments[liveIndex] : null;
    const targetIndex = deployments.findIndex(
        (d, i) => i > Math.max(liveIndex, -1) && d.status === 'succeeded' && d.sha !== liveSha,
    );
    const target = targetIndex >= 0 ? deployments[targetIndex] : null;
    const liveFor = target ? servedFor(target.created_at, deployments[targetIndex - 1]?.created_at) : null;

    const row = (label: string, d: DeploymentRow | null, note: ReactNode, tone: 'now' | 'next') => (
        <div
            className={cn(
                'flex flex-col gap-0.5 rounded-md px-3 py-2',
                tone === 'now' ? 'bg-subtle' : 'border border-line',
            )}
        >
            <span className="text-meta text-fg-subtle">{label}</span>
            {d ? (
                <>
                    <span className="flex min-w-0 items-baseline gap-2 text-body text-fg">
                        <span className="font-mono text-mono-sm">{shortSha(d.sha)}</span>
                        <span className="truncate">{d.message}</span>
                    </span>
                    <span className="text-meta text-fg-muted">{note}</span>
                </>
            ) : (
                <span className="text-body text-fg-muted">{note}</span>
            )}
        </div>
    );

    return (
        <span className="flex flex-col gap-2 pt-1">
            {row(
                'Serving now',
                live,
                live ? (
                    <>
                        {live.actor}, <Time at={live.created_at} />
                    </>
                ) : liveSha ? (
                    `${shortSha(liveSha)}, not in the recent deploys`
                ) : (
                    'Nothing is serving yet.'
                ),
                'now',
            )}
            <span aria-hidden="true" className="pl-3 text-fg-subtle">
                ↓
            </span>
            {row(
                'Will serve',
                target,
                target ? (
                    <>
                        {target.actor}, <Time at={target.created_at} />
                        {liveFor && <>; was live for {liveFor}</>}
                    </>
                ) : (
                    'The release before this one, if the server still keeps it.'
                ),
                'next',
            )}
            <span className="pt-1 text-ui text-fg-muted">
                Sokmo points <code className={code}>current</code> at it and restarts the processes. Migrations that ran
                since stay as they are. You can deploy again any time.
            </span>
        </span>
    );
}

/**
 * The site's releases, newest on top, as E's rows: the sha, a state pill,
 * the commit message with who shipped it, and when. The serving release is
 * washed green with a bar on its left edge; a release that was rolled back
 * is struck through.
 */
function ReleaseLineage({
    deployments,
    liveSha,
}: {
    deployments: SiteShowPageProps['deployments'];
    liveSha?: string | null;
    repo?: string | null;
}) {
    const liveId = deployments.find((d) => d.status === 'succeeded' && liveSha && d.sha === liveSha)?.id;
    return (
        <ol className="flex flex-col px-2 pt-1 pb-2">
            {deployments.map((deployment) => {
                const look = lookFor(deploymentStatus, deployment.status);
                const state = releaseState(deployment.status, deployment.id === liveId);
                const word = state === 'live' ? 'Serving' : state === 'shipped' ? 'Shipped' : look.label;
                const tone = state === 'live' ? 'ok' : state === 'shipped' ? 'neutral' : look.tone;
                return (
                    <li
                        key={deployment.id}
                        className={cn(
                            'relative grid grid-cols-[88px_minmax(0,1fr)_36px] items-center gap-x-3 gap-y-1 rounded-md px-2 py-[9px] transition-colors duration-[120ms] hover:bg-hover sm:grid-cols-[96px_112px_minmax(0,1fr)_48px]',
                            state === 'live' &&
                                'bg-accent-muted shadow-[inset_2px_0_0_var(--color-accent-fg)] hover:bg-accent-muted',
                        )}
                    >
                        <span
                            title={deployment.sha}
                            className="row-span-2 font-mono text-[12px] font-medium text-fg sm:row-span-1"
                        >
                            {shortSha(deployment.sha)}
                        </span>
                        <span className="col-start-2 row-start-2 sm:col-start-auto sm:row-start-auto">
                            <StatusPill tone={tone}>{word}</StatusPill>
                        </span>
                        <span className="col-start-2 row-start-1 min-w-0 sm:col-start-auto sm:row-start-auto">
                            <Link
                                href={`/deployments/${deployment.id}`}
                                className={cn(
                                    'stretch-link block truncate text-[12.5px]',
                                    state === 'rolled-back' ? 'text-fg-muted line-through' : 'text-fg',
                                )}
                                title={deployment.message}
                            >
                                {deployment.message}
                            </Link>
                            <small className="block truncate font-mono text-[10.5px] text-fg-subtle max-sm:hidden">
                                {byWhom(deployment.trigger, deployment.actor)}
                                {deployment.duration_ms !== null &&
                                    deployment.duration_ms !== undefined &&
                                    ` · ${formatDuration(deployment.duration_ms)}`}
                            </small>
                        </span>
                        <Time
                            at={deployment.created_at}
                            mode="short"
                            className="num row-span-2 text-right text-[11px] text-fg-subtle sm:row-span-1"
                        />
                    </li>
                );
            })}
        </ol>
    );
}

/** The worker's instances and the queues they take jobs from. */
function WorkerDetail({ daemon, site }: { daemon: Daemon; site: SiteDetail }) {
    const instances = workerInstances(daemon.unit_name, site.workers ?? 1);
    const queues = site.queues ?? [];
    return (
        <div className="flex flex-col gap-1.5 pl-[18px] text-xs text-fg-muted">
            {instances.length > 1 && (
                <ul aria-label="Worker instances" className="flex flex-wrap gap-1.5">
                    {instances.map((unit) => (
                        <li key={unit} title={unit} className="font-mono text-meta text-fg-muted">
                            <span aria-hidden="true">@{unit.split('@')[1]?.replace('.service', '')}</span>
                            <span className="sr-only">{unit}</span>
                        </li>
                    ))}
                </ul>
            )}
            <p>
                {queues.length === 0 ? (
                    'Takes jobs from the default queue.'
                ) : (
                    <>
                        Queues, first to last:{' '}
                        <span className="font-mono text-fg [overflow-wrap:anywhere]">{queues.join(' → ')}</span>
                    </>
                )}
            </p>
        </div>
    );
}

/** Aliases, the www redirect, workers and queues, saved with PUT /sites/{site}. */
function SiteSettingsCard({
    site,
    workerUnit,
    canManage,
}: {
    site: SiteDetail;
    workerUnit?: string;
    canManage: boolean;
}) {
    type Settings = SiteSettingsValue & { port: number | '' };
    const initial: Settings = {
        port: site.port ?? '',
        aliases: site.aliases ?? [],
        www_redirect: site.www_redirect ?? false,
        workers: site.workers ?? 1,
        queues: site.queues ?? [],
    };
    const form = useForm<Settings>(initial);
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const errors = form.errors as Record<string, string | undefined>;

    function change(next: SiteSettingsValue) {
        // A field the user changes loses its old server errors, including `aliases.3`.
        const changed = (Object.keys(next) as Array<keyof SiteSettingsValue>).filter(
            (key) => JSON.stringify(next[key]) !== JSON.stringify(form.data[key]),
        );
        const stale = Object.keys(errors).filter((key) =>
            changed.some((field) => key === field || key.startsWith(`${field}.`)),
        );
        if (stale.length > 0) {
            form.clearErrors(...(stale as Array<keyof Settings>));
        }
        form.setData({ ...form.data, ...next });
    }

    const changedCount = (Object.keys(initial) as Array<keyof Settings>).filter(
        (key) => JSON.stringify(form.data[key]) !== JSON.stringify(initial[key]),
    ).length;

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        form.put(`/sites/${site.id}`, {
            preserveScroll: true,
            onSuccess: () => form.setDefaults(),
            onError: focusError,
        });
    }

    return (
        <Card as="section" aria-labelledby="site-settings-title">
            <CardHeader
                id="site-settings-title"
                title="Domains and workers"
                icon="domain"
                description="Port, aliases, the www redirect, queue workers and their queues."
            />
            <form ref={formRef} onSubmit={submit} noValidate className="flex flex-col">
                <fieldset disabled={!canManage} className="flex min-w-0 flex-col gap-6 p-4">
                    <legend className="sr-only">Domains and workers</legend>
                    <Field label="Port" error={form.errors.port}>
                        {({ id, describedBy, invalid }) => (
                            <TextInput
                                id={id}
                                mono
                                type="number"
                                min={1024}
                                max={65535}
                                aria-describedby={describedBy}
                                aria-invalid={invalid}
                                value={form.data.port}
                                onChange={({ target }) => {
                                    form.clearErrors('port');
                                    form.setData('port', target.value === '' ? '' : Number(target.value));
                                }}
                            />
                        )}
                    </Field>
                    <SiteSettingsFields
                        domain={site.domain}
                        value={form.data}
                        onChange={change}
                        errors={errors}
                        disabled={form.processing || !canManage}
                        workerUnit={workerUnit}
                    />
                </fieldset>
                {canManage ? (
                    form.isDirty || form.processing ? (
                        <div className="sticky bottom-0 z-10 flex min-h-14 flex-wrap items-center gap-x-4 gap-y-2 border-t border-line bg-canvas px-4 py-2.5">
                            <p className="min-w-0 flex-[1_1_240px] text-ui text-fg-muted">
                                <span className="font-medium text-fg">{plural(changedCount, 'unsaved change')}</span> ·
                                saving rewrites the Caddy block and the worker units on{' '}
                                {site.server_name ?? 'the server'}.
                            </p>
                            <div className="flex flex-wrap gap-2">
                                {!form.processing && (
                                    <Button
                                        variant="default"
                                        onClick={() => {
                                            form.reset();
                                            form.clearErrors();
                                        }}
                                    >
                                        Discard
                                    </Button>
                                )}
                                <Button type="submit" loading={form.processing} loadingText="Saving…">
                                    Save changes
                                </Button>
                            </div>
                        </div>
                    ) : (
                        <p className="border-t border-line-muted px-4 py-3 text-meta text-fg-muted">
                            Change a field and a save bar appears. Saving rewrites the Caddy block and the worker units
                            on {site.server_name ?? 'the server'}.
                        </p>
                    )
                ) : (
                    <p className="border-t border-line-muted px-4 py-3 text-xs text-fg-muted">
                        Only owners and admins can change these settings.
                    </p>
                )}
            </form>
        </Card>
    );
}

interface SetupBannerProps {
    status: 'pending' | 'running' | 'failed';
    error?: string | null;
    serverName?: string;
    serverId?: string;
    busy: boolean;
    actionError?: string | null;
    onRetry: () => void;
    canManage: boolean;
}

/** Where the site's units, Caddy block, timer and database are, until they are all on the server. */
function SetupBanner({ status, error, serverName, serverId, busy, actionError, onRetry, canManage }: SetupBannerProps) {
    const failed = status === 'failed';
    const hostKey = failed && isHostKeyMismatch(error);
    const on = serverName ? ` on ${serverName}` : '';
    return (
        <Card
            as="section"
            aria-labelledby="site-setup-title"
            tone={failed ? 'danger' : 'subtle'}
            className="flex items-start gap-3 px-4 py-3.5"
        >
            <span className="mt-0.5 shrink-0">
                {failed ? (
                    <CircleX size={16} aria-hidden="true" className="text-danger-fg" />
                ) : status === 'running' ? (
                    <Spinner size={16} className="text-info-fg" />
                ) : (
                    <Clock size={16} aria-hidden="true" className="text-info-fg" />
                )}
            </span>
            <div className="flex min-w-0 flex-1 flex-col gap-2" aria-live="polite">
                <h2 id="site-setup-title" className="text-sm font-semibold">
                    {failed
                        ? 'The site setup failed'
                        : status === 'running'
                          ? `Setting the site up${on}`
                          : 'The site setup is waiting'}
                </h2>
                <p className="text-sm text-fg">
                    {failed
                        ? 'Couldn’t put the systemd units, Caddy block, timer or database on the server. Fix the cause, then retry.'
                        : status === 'running'
                          ? 'Writing the systemd units, the Caddy block, the timer and the database. Deploys work once this is done.'
                          : `It starts as soon as the server${on} is ready. Deploys work once it is done.`}
                </p>
                {failed && error && (
                    <pre
                        tabIndex={0}
                        className="max-h-56 overflow-auto rounded-md border border-code-line bg-code px-3 py-2.5 font-mono text-xs leading-relaxed whitespace-pre-wrap text-code-fg [overflow-wrap:anywhere]"
                    >
                        {error}
                    </pre>
                )}
                {hostKey && (
                    <p className="text-sm font-medium">
                        Sokmo didn’t connect because {serverName ?? 'the server'} showed a different SSH host key than
                        the one Sokmo trusted. Check the key on the server page before you retry.
                    </p>
                )}
                {failed && (
                    <div className="flex flex-col items-start gap-3 pt-1">
                        <FormAlert title="Couldn’t retry" messages={[actionError]} className="bg-panel" />
                        <div className="flex flex-wrap gap-2">
                            {hostKey && serverId && (
                                <Button href={`/servers/${serverId}#host-key`} icon="firewall">
                                    Check the host key
                                </Button>
                            )}
                            {canManage ? (
                                <Button
                                    icon="restart"
                                    variant={hostKey ? 'default' : 'primary'}
                                    onClick={onRetry}
                                    loading={busy}
                                    loadingText="Retrying…"
                                >
                                    Retry setup
                                </Button>
                            ) : (
                                <p className="text-xs text-fg-muted">An owner or admin can retry the setup.</p>
                            )}
                        </div>
                    </div>
                )}
            </div>
        </Card>
    );
}

// ---------------------------------------------------------------- E site page parts

const ok = (check: HealthCheck) => check.status_code > 0 && check.status_code < 400;

function pct(sorted: number[], q: number): number | null {
    if (sorted.length === 0) return null;
    const i = (sorted.length - 1) * q;
    const lo = Math.floor(i);
    const hi = Math.ceil(i);
    return sorted[lo] + (sorted[hi] - sorted[lo]) * (i - lo);
}

function goodTimes(checks: HealthCheck[]): number[] {
    return checks
        .filter(ok)
        .map((c) => c.response_ms)
        .filter((v) => typeof v === 'number')
        .sort((a, b) => a - b);
}

/**
 * The last checks of /up as E's strip: one bar per check, its height the
 * response time; a failed check is a full-height red bar. Hover or the
 * arrow keys name the check.
 */
function HealthStrip({ pulse, path, tall = false }: { pulse: HealthCheck[]; path: string; tall?: boolean }) {
    const checks = pulse.slice(-60);
    const times = goodTimes(checks);
    const max = Math.max(1, ...times);
    const good = checks.filter(ok).length;
    const p50 = pct(times, 0.5);
    const p95 = pct(times, 0.95);
    return (
        <Card as="section" aria-labelledby="pulse-title" className="px-4 pt-3.5 pb-3.5">
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
                <h2 id="pulse-title" className="text-title">
                    Health
                </h2>
                <span className="text-[12px] text-fg-muted">
                    last {checks.length > 0 ? plural(checks.length, 'check') : 'checks'} of{' '}
                    <code className="font-mono">{path}</code>
                </span>
                <span className="num flex w-full flex-wrap items-center gap-x-4 gap-y-1 text-[11.5px] text-fg-muted sm:ml-auto sm:w-auto">
                    {checks.length > 0 && (
                        <span>
                            <b className="font-medium text-fg">{good}</b>/{checks.length} ok
                        </span>
                    )}
                    {p50 !== null && (
                        <span>
                            p50 <b className="font-medium text-fg">{Math.round(p50)} ms</b>
                        </span>
                    )}
                    {p95 !== null && (
                        <span>
                            p95 <b className="font-medium text-fg">{Math.round(p95)} ms</b>
                        </span>
                    )}
                    <span className="ui-live">
                        <i />
                        LIVE
                    </span>
                </span>
            </div>
            {checks.length === 0 ? (
                <p className="mt-3.5 rounded-md border border-dashed border-line-strong/70 px-3 py-3 text-[12px] text-fg-subtle">
                    No checks yet. Sokmo asks {path} every minute once the site serves a release.
                </p>
            ) : (
                <Bars
                    className="mt-3.5"
                    height={tall ? 82 : 44}
                    gap={3}
                    label={`Health checks: ${good} of ${checks.length} answered ok; p95 ${p95 === null ? 'n/a' : `${Math.round(p95)} ms`}`}
                    format={(v) => `${Math.round(v)} ms`}
                    data={checks.map((check) => ({
                        label: String(check.status_code),
                        detail: `/up ${check.status_code} · ${formatClockSafe(check.checked_at)}`,
                        parts: ok(check)
                            ? [
                                  {
                                      value: Math.max(check.response_ms, max * 0.18),
                                      tone: 'ok' as const,
                                      name: `${check.response_ms} ms`,
                                  },
                              ]
                            : [
                                  {
                                      value: max,
                                      tone: 'bad' as const,
                                      name: `failed (${check.status_code || 'no answer'})`,
                                  },
                              ],
                    }))}
                    axis={[checks[0]?.checked_at ? formatClockSafe(checks[0].checked_at) : '', 'now']}
                />
            )}
        </Card>
    );
}

function formatClockSafe(at: string | null | undefined): string {
    if (!at) return '';
    const date = new Date(at);
    return Number.isNaN(date.getTime())
        ? ''
        : date.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false });
}

function ageParts(at: string): { value: number; unit: string } {
    const minutes = Math.max(0, Math.round((Date.now() - new Date(at).getTime()) / 60000));
    if (minutes < 60) return { value: minutes, unit: 'min ago' };
    const hours = Math.round(minutes / 60);
    if (hours < 48) return { value: hours, unit: hours === 1 ? 'hour ago' : 'hours ago' };
    return { value: Math.round(hours / 24), unit: 'days ago' };
}

function SiteKpis({
    pulse,
    latest,
    liveDeploy,
    sha,
}: {
    pulse: HealthCheck[];
    latest?: DeploymentRow;
    liveDeploy?: DeploymentRow;
    sha?: string | null;
}) {
    const times = goodTimes(pulse);
    const p95 = pct(times, 0.95);
    const p50 = pct(times, 0.5);
    const good = pulse.filter(ok).length;
    const share = pulse.length ? (good / pulse.length) * 100 : null;
    const latestLook = latest ? lookFor(deploymentStatus, latest.status) : null;
    const age = latest ? ageParts(latest.created_at) : null;
    return (
        <section aria-label="Site numbers" className="grid grid-cols-2 gap-2 sm:gap-2.5 lg:grid-cols-4">
            {p95 !== null ? (
                <Kpi
                    label="p95 /up"
                    icon="clock"
                    tone={p95 >= 500 ? 'warn' : 'ok'}
                    value={Math.round(p95)}
                    unit="ms"
                    foot={p50 !== null ? `p50 ${Math.round(p50)} ms · last ${pulse.length}` : undefined}
                />
            ) : (
                <Kpi label="p95 /up" icon="clock" tone="neutral" value="n/a" foot="no answers yet" />
            )}
            {share !== null ? (
                <Kpi
                    label="Checks ok"
                    icon="health"
                    tone={share >= 99.9 ? 'ok' : share >= 99 ? 'warn' : 'bad'}
                    value={share}
                    decimals={share === 100 ? 0 : 2}
                    unit="%"
                    foot={`${pulse.length - good} failed · last ${pulse.length}`}
                />
            ) : (
                <Kpi label="Checks ok" icon="health" tone="neutral" value="n/a" foot="no checks yet" />
            )}
            {latest && age && latestLook ? (
                <Kpi
                    label="Last deploy"
                    icon="deploy"
                    tone={
                        latestLook.tone === 'neutral'
                            ? 'neutral'
                            : latestLook.tone === 'done'
                              ? 'neutral'
                              : latestLook.tone
                    }
                    value={age.value}
                    unit={age.unit}
                    foot={
                        <>
                            <span
                                className={cn(
                                    latestLook.tone === 'bad' && 'text-danger-fg',
                                    latestLook.tone === 'warn' && 'text-attention-fg',
                                    latestLook.tone === 'info' && 'text-info-fg',
                                )}
                            >
                                {latestLook.label.toLowerCase()}
                            </span>{' '}
                            · {shortSha(latest.sha)}
                        </>
                    }
                />
            ) : (
                <Kpi label="Last deploy" icon="deploy" tone="neutral" value="none" foot="nothing shipped yet" />
            )}
            <Kpi
                label="Release"
                icon="release"
                tone="brand"
                mono
                value={sha ? shortSha(sha) : 'none'}
                foot={liveDeploy ? <Time at={liveDeploy.created_at} mode="date" prefix="serving since " /> : 'serving'}
            />
        </section>
    );
}

/** How long each recent deploy took, as bars (failed ones in red). */
function DeployDurations({ deployments }: { deployments: DeploymentRow[] }) {
    const timed = deployments
        .filter((d) => typeof d.duration_ms === 'number' && d.duration_ms > 0)
        .slice(0, 20)
        .reverse();
    if (timed.length < 2) return null;
    const avg = timed.reduce((s, d) => s + (d.duration_ms ?? 0), 0) / timed.length;
    return (
        <div className="flex items-end gap-4 px-4 pb-2">
            <div className="shrink-0 pb-1">
                <p className="lbl">Deploy time</p>
                <p className="num mt-1.5 text-[15px] font-medium text-fg">
                    {formatDuration(avg)}
                    <small className="ml-1 text-[11px] font-normal text-fg-subtle">avg</small>
                </p>
            </div>
            <Bars
                className="min-w-0 flex-1"
                height={36}
                gap={4}
                barMax={18}
                label={`Deploy time of the last ${timed.length} deploys, ${formatDuration(avg)} on average`}
                format={(v) => formatDuration(v)}
                data={timed.map((d) => ({
                    label: shortSha(d.sha),
                    detail: `${shortSha(d.sha)} · ${lookFor(deploymentStatus, d.status).label}`,
                    parts: [
                        {
                            value: d.duration_ms ?? 0,
                            tone:
                                d.status === 'succeeded'
                                    ? ('ok' as const)
                                    : d.status === 'running'
                                      ? ('info' as const)
                                      : ('bad' as const),
                            name: 'took',
                        },
                    ],
                }))}
            />
        </div>
    );
}

/** Response time of /up over the last checks: the median line in a p50–p95 band from a rolling window. */
function ResponseCard({ pulse }: { pulse: HealthCheck[] }) {
    const window = 8;
    const points = pulse.map((check, i) => {
        const slice = goodTimes(pulse.slice(Math.max(0, i - window + 1), i + 1));
        return {
            v: ok(check) ? check.response_ms : null,
            t: check.checked_at,
            lo: pct(slice, 0.5),
            hi: pct(slice, 0.95),
        };
    });
    if (points.filter((p) => p.v !== null).length < 3) return null;
    const last = [...points].reverse().find((p) => p.v !== null);
    return (
        <Card as="section" aria-labelledby="response-title">
            <CardHeader id="response-title" title="Response time" icon="clock" description={`/up · band p50–p95`} />
            <div className="px-4 pt-3 pb-4">
                <LineChart
                    label={`Response time of the last ${pulse.length} checks; latest ${last?.v ?? 'n/a'} ms`}
                    points={points}
                    format={(v) => `${Math.round(v)} ms`}
                    height={96}
                    grid
                    yMin={0}
                    padTop={12}
                    axis={[formatClockSafe(pulse[0]?.checked_at), 'now']}
                />
            </div>
        </Card>
    );
}
