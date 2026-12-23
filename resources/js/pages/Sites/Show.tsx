import { markDeploys, passed as ok, type ChartCheck } from '@/lib/health';
import { CheckboxCard } from '@/components/Checkbox';
import { FormLayout, Context } from '@/layouts/FormLayout';
import { ActionBar } from '@/components/ActionBar';
import { Link, router, useForm, usePage } from '@inertiajs/react';
import { ExternalLink } from '@/components/icons';
import { SiteMark } from '@/components/SiteMark';
import { useLayoutEffect, useEffect, useRef, useState, type FormEvent } from 'react';

import { ConfirmButton, RestartPostgresButton } from '@/components/Actions';
import { StatusPill } from '@/components/Badge';
import { Reaction, Who } from '@/components/notifications/Outages';
import { AnswerTimes, useAnswerRange } from '@/components/AnswerTimes';
import { Bars, Heatmap } from '@/components/charts';
import { StepTimeline } from '@/components/deploy/StepTimeline';
import { RuntimeChip } from '@/components/icons/Chips';
import { Kpi, latencyTile } from '@/components/Kpi';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Field, TextInput } from '@/components/Field';
import { Cell, columnsFrom, DataTable, Row, type Column } from '@/components/DataTable';
import { Dialog } from '@/components/Dialog';
import { previewDeploy } from '@/components/deploy/DeployDialog';
import { Ident } from '@/components/Ident';
import { Time } from '@/components/Time';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { FirstDeploy } from '@/components/FirstDeploy';
import { Banner, FormAlert } from '@/components/FormAlert';
import { PageHeader } from '@/components/PageHeader';
import { OutputText } from '@/components/deploy/OutputText';
import { StepChecklist, type ChecklistItem } from '@/components/Steps';
import { SiteDomainsCard } from '@/components/SiteDomains';
import { OutputLines } from '@/components/OutputLines';
import { phpMoves } from '@/components/SitePhp';
import { SiteRunsCard } from '@/components/SiteRuns';
import { SiteNameField, WorkerFields, type WorkerSettingsValue } from '@/components/SiteSettingsFields';
import { SiteStoryBanner } from '@/components/SiteStoryBanner';
import { StatusMark } from '@/components/StatusLed';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { useHotkey } from '@/hooks/useHotkeys';
import { useChangedKeys } from '@/hooks/useChanges';
import { useListMotion } from '@/hooks/useListMotion';
import { useLivePoll } from '@/hooks/useLivePoll';
import { useSiteSwitcher } from '@/hooks/useSiteSwitcher';
import { useRovingFocus } from '@/hooks/useRovingFocus';
import { useUrlState } from '@/hooks/useUrlState';
import {
    formatDuration,
    formatLatency,
    formatNumber,
    formatPercent,
    formatTime,
    percentDigits,
    plural,
    shortSha,
} from '@/lib/format';
import { ariaKeys, withShortcut } from '@/lib/hotkeys';
import { siteStory } from '@/lib/siteStory';
import { isHostKeyMismatch } from '@/lib/hostKey';
import { BackupsPanel } from '@/pages/Sites/Backups';
import { DatabasePanel } from '@/pages/Sites/Database';
import { LogsPanel } from '@/pages/Sites/Logs';
import { QueuePanel, WorkerDetail } from '@/pages/Sites/Queue';
import { EnvironmentPanel } from '@/pages/Sites/Environment';
import { byWhom, deploymentLook, lookFor, processStatus, siteStatus, type StatusLook } from '@/lib/status';
import { releaseLook } from '@/components/Release';
import { SshAccessCard } from '@/components/SshAccessCard';
import { announce } from '@/lib/announce';
import { cn } from '@/lib/cn';
import type {
    Daemon,
    DeploymentRow,
    HealthCheck,
    OutputLine,
    PublicId,
    RestartableDaemon,
    SiteDetail,
} from '@/types/models';
import type { SiteShowPageProps } from '@/types/pages';
import { named, Picker } from '@/components/Picker';

function daemonLook(daemon: Daemon): StatusLook {
    // The timer can be active while the runs it should start never happen.
    if (daemon.stopped_at) return { label: 'Not running', tone: 'bad', icon: 'badge-failed' };
    return lookFor(processStatus, daemon.status.toLowerCase());
}

const daemonLabel: Record<Daemon['kind'], string> = {
    web: 'Web server',
    worker: 'Queue worker',
    scheduler: 'Scheduler (timer)',
};

/** When `schedule:run` last ran, as the last server check saw it. */
function SchedulerDetail({ daemon, onOpenLog }: { daemon: Daemon; onOpenLog: () => void }) {
    const lastRun = daemon.last_run_at;
    return (
        <p className="pl-[18px] text-xs leading-normal text-fg-muted">
            {daemon.stopped_at ? (
                <>
                    Scheduled tasks are not running.{' '}
                    {lastRun ? <Time at={lastRun} prefix="Last run " focusable /> : 'No run seen yet'}.
                </>
            ) : lastRun ? (
                <>
                    <Time at={lastRun} prefix="Last seen running " focusable />. Checked every 5 minutes.
                </>
            ) : (
                'Waiting for the first run. Checked every 5 minutes.'
            )}
            {daemon.last_run_failed && ' That run failed.'}
            {(daemon.stopped_at || daemon.last_run_failed) && (
                <>
                    {' '}
                    <button
                        type="button"
                        onClick={onOpenLog}
                        className="tap-compact rounded-sm text-accent-fg hover:underline"
                    >
                        Open the log
                    </button>
                </>
            )}
        </p>
    );
}

/** Errors the deploy and rollback actions can come back with. */
const actionErrorKeys = ['deploy', 'sha', 'release_id'] as const;

const restartable = (kind: Daemon['kind']): kind is RestartableDaemon => kind === 'web' || kind === 'worker';

type RestartTarget = RestartableDaemon | 'all';
const restartWords: Record<RestartTarget, { question: string; what: string; effect: string }> = {
    web: {
        question: 'Restart the web server?',
        what: 'the web server',
        effect: 'Requests that arrive in the second it takes may fail.',
    },
    worker: {
        question: 'Restart the queue worker?',
        what: 'the queue worker',
        effect: 'A job that is running now stops and goes back on the queue.',
    },
    all: {
        question: 'Restart everything of this site?',
        what: 'the web server and the queue worker',
        effect: 'Requests that arrive in the second it takes may fail, and a job that is running now goes back on the queue. The scheduler starts fresh every minute by itself.',
    },
};
const isRestartTarget = (value: string): value is RestartTarget => Object.hasOwn(restartWords, value);

/** Inline code in running text. */
const code = 'rounded-sm bg-hover px-1 py-px font-mono text-meta text-fg';

export default function SitesShow({
    site,
    deployments,
    daemons,
    live_logs = false,
    pulse,
    answers_day,
    answers_week,
    answers_month,
    releases_kept,
    rollback_target,
    can_manage,
    can_deploy,
    uptime_days,
    status_page,
    incident_page,
    latest_steps,
    setup_stage,
    setup_php = [],
    php,
    ssh_access,
    database,
    database_choice,
    database_host,
    queue_status,
    worker_states,
    domains,
    env_keys = [],
    env_plain,
    storage_connections = [],
    backups,
    outage,
    failed_build,
}: SiteShowPageProps) {
    const canManage = can_manage === true;
    const canRemove = ssh_access?.agent || site.server_unreachable;
    const canDeploy = can_deploy === true && !site.removing;
    const switcher = useSiteSwitcher(site);
    const pageErrors = usePage().props.errors as Record<string, string | undefined> | undefined;
    const [busy, setBusy] = useState(false);
    const [rollback, setRollback] = useState<SiteShowPageProps['rollback_target']>(null);
    const [dirty, setDirty] = useState(false);
    const [actionErrors, setActionErrors] = useState<Record<string, string | undefined>>({});
    const [settingUp, setSettingUp] = useState(false);
    const [setupError, setSetupError] = useState<string | null>(null);
    const [restarting, setRestarting] = useState<RestartTarget | null>(null);
    const [restartError, setRestartError] = useState<string | null>(null);
    const deploying =
        site.status === 'deploying' || deployments.some((d) => d.status === 'running' || d.status === 'queued');
    const environmentPending = site.environment_status === 'pending';
    const setupStatus = site.setup_status ?? 'ok';
    // Before the first setup ends there is nothing to deploy to. Later a setup only writes new settings.
    const setUp = setupStatus === 'ok' || Boolean(site.release_id);
    // Until the first deploy a checklist leads, and it holds the only deploy button.
    const beforeFirst = !site.release_id && !site.release_unknown && deployments.length === 0;
    const setupBusy = setupStatus === 'running' || setupStatus === 'pending';

    // Everything a deploy changes: the step list and the kept releases too, and the top bar's
    // fleet summary, so nothing on the page is left showing the deploy as running.
    const movingDomain = domains?.change?.state === 'queued' || domains?.change?.state === 'running';
    const working =
        Boolean(site.removing) || deploying || setupBusy || environmentPending || movingDomain || phpMoves(php);
    useLivePoll(working, 3000, [
        'env_keys',
        'domains',
        'ssh_access',
        'site',
        'deployments',
        'daemons',
        'pulse',
        'latest_steps',
        'setup_stage',
        'setup_php',
        'php',
        'database_host',
        'database_choice',
        'releases_kept',
        'rollback_target',
        'outage',
        'failed_build',
        'fleet',
    ]);

    function runSetup(restartHost?: string) {
        router.post(
            restartHost ? `/servers/${restartHost}/maintenance` : `/sites/${site.id}/setup`,
            restartHost ? { operation: 'restart_postgres', retry_site: site.id } : {},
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

    function restart(daemon: RestartTarget) {
        router.post(
            `/sites/${site.id}/restart`,
            // Without a name, both restart.
            daemon === 'all' ? {} : { daemon },
            {
                preserveScroll: true,
                onStart: () => {
                    setRestarting(daemon);
                    setRestartError(null);
                },
                onError: (errors) =>
                    setRestartError(errors.daemon ?? Object.values(errors)[0] ?? 'Couldn’t restart it.'),
                onFinish: () => {
                    setRestarting(null);
                    setRestartAsk(null);
                },
            },
        );
    }

    function restore() {
        if (!rollback || busy) return;
        const { release_id, live_id, sha } = rollback;
        setBusy(true);
        setActionErrors({});
        router.post(
            `/sites/${site.id}/rollback`,
            { release_id, live_id, sha },
            {
                onError: setActionErrors,
                onFinish: () => {
                    setBusy(false);
                    setRollback(null);
                },
            },
        );
    }

    const actionMessages = actionErrorKeys.map((key) => actionErrors[key] ?? pageErrors?.[key]);

    const [tab, setTab] = useUrlState('tab', 'overview');
    const openTab = siteTabs.find((value) => value === tab) ?? 'overview';
    const answerView = useAnswerRange(answers_day);
    // Between deploys only the health checks move, once a minute.
    useLivePoll(
        !working && openTab === 'overview',
        60_000,
        [
            'pulse',
            'uptime_days',
            'site',
            'outage',
            'failed_build',
            'fleet',
            'answers_day',
            ...(answerView.prop ? [answerView.prop] : []),
        ],
        'pause',
    );
    const [logSource, setLogSource] = useUrlState('source', 'web');
    /** The restart that ⌘K or the banner asks about. The buttons under Processes have their own dialogs. */
    const [restartAsk, setRestartAsk] = useState<RestartTarget | null>(null);
    const lastAsk = useRef<RestartTarget>('web');
    if (restartAsk) lastAsk.current = restartAsk;
    const canRestart = canDeploy && setupStatus === 'ok' && !environmentPending;
    const emptyDeploys = (
        <EmptyState
            art="deploys"
            title="No deployments yet"
            level="h3"
            action={
                canDeploy &&
                setupStatus === 'ok' && (
                    <EmptyStateAction onClick={() => previewDeploy(site.id)} loading={deploying}>
                        Deploy now
                    </EmptyStateAction>
                )
            }
        >
            {setupStatus !== 'ok'
                ? 'Finish site setup before the first deploy.'
                : canDeploy
                  ? `Deploy the latest build from ${site.branch ?? 'your branch'}.`
                  : 'Ask a team member with deploy access to ship the first build.'}
        </EmptyState>
    );
    const latest = deployments[0];
    const checks = markDeploys(pulse, deployments);

    // ⌘K hands over here: `?confirm=rollback`, `?confirm=restart-web`, `-worker` or `-all` open the confirm,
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
        } else if (confirm === 'rollback' && canDeploy && !deploying) {
            if (!rollback_target) setActionErrors({ release_id: 'No previous healthy release is available.' });
            setRollback(rollback_target);
        } else if (confirm?.startsWith('restart-') && canDeploy) {
            setTab('overview');
            const target = confirm.slice('restart-'.length);
            if (canRestart && isRestartTarget(target)) setRestartAsk(target);
        }
        // Read once, when the page opens.
    }, []);

    useHotkey('d', () => previewDeploy(site.id), {
        description: 'Deploy now',
        group: 'This site',
        enabled: canDeploy && setUp && !setupBusy && !environmentPending && !deploying && !busy && !dirty,
    });
    useHotkey('r', () => setRollback(rollback_target), {
        description: 'Roll back',
        group: 'This site',
        enabled: canDeploy && !environmentPending && !deploying && !busy && !dirty && Boolean(rollback_target),
    });
    useHotkey('e', () => setTab('environment'), {
        description: 'Environment',
        group: 'This site',
    });
    useHotkey('l', () => latest && router.visit(`/deployments/${latest.id}`), {
        description: 'Latest deploy’s log',
        group: 'This site',
        enabled: Boolean(latest),
    });

    const siteLook = lookFor(siteStatus, site.status);
    const lastStatus = useRef(site.status);
    useEffect(() => {
        if (lastStatus.current === site.status) return;
        lastStatus.current = site.status;
        announce(`${site.name} is now ${siteLook.label.toLowerCase()}.`);
    }, [site.status]);

    if (site.removing) {
        return (
            <>
                <PageHeader crumbs={[{ label: 'Sites', href: '/sites' }, { label: site.name }]} title={site.name} />
                <Banner tone="info">
                    <span role="status">Removing… This may take several minutes.</span>
                </Banner>
            </>
        );
    }

    const story = siteStory({
        site,
        latest,
        steps: latest_steps,
        daemons,
        failedBuild: failed_build,
        rollbackSha: rollback_target?.sha,
        canDeploy: canDeploy && !environmentPending,
        canRestart,
        toldDown: Boolean(outage),
    });
    const lastCheck = pulse[pulse.length - 1];
    const liveDeploy = deployments.find((d) => d.status === 'succeeded' && d.release_id === site.release_id);

    return (
        <>
            <PageHeader
                crumbs={[
                    { label: 'Sites', href: '/sites' },
                    {
                        label: site.name,
                        switcher,
                    },
                ]}
                truncateTitle
                title={
                    <span className="flex min-w-0 items-center gap-3.5">
                        <span
                            aria-hidden="true"
                            className="grid size-[42px] shrink-0 place-items-center rounded-[9px] border border-line-strong/70 bg-subtle text-fg-2 max-sm:hidden"
                        >
                            <SiteMark site={site} size={20} />
                        </span>
                        <span className="min-w-0 sm:truncate" title={site.name}>
                            {site.name}
                        </span>
                    </span>
                }
                badge={
                    <>
                        {environmentPending && <StatusPill tone="info">Environment pending</StatusPill>}
                        <StatusPill tone={siteLook.tone}>
                            {siteLook.label}
                            {lastCheck && site.status === 'up' ? ` · ${lastCheck.status_code}` : ''}
                        </StatusPill>
                    </>
                }
                description={
                    <div className="flex min-w-0 flex-col gap-1 sm:pl-14">
                        <a
                            href={`https://${site.domain}`}
                            target="_blank"
                            rel="noopener noreferrer"
                            title={`Open ${site.domain} in a new tab`}
                            className="tap-compact inline-flex max-w-full items-center gap-1.5 self-start pointer-coarse:my-2 pointer-coarse:py-1.5 text-fg-muted underline-offset-4 hover:text-fg hover:underline pointer-coarse:min-h-7"
                        >
                            <span className="min-w-0 sm:truncate">{site.domain}</span>
                            <ExternalLink size={13} aria-hidden="true" className="shrink-0" />
                            <span className="sr-only"> (opens in a new tab)</span>
                        </a>
                        <span className="flex flex-wrap items-center gap-x-3.5 gap-y-1 font-mono text-[11.5px] text-fg-muted pointer-coarse:gap-y-2 pointer-coarse:[&>span]:min-w-0 pointer-coarse:[&>span]:inline-flex pointer-coarse:[&>span]:min-h-9 pointer-coarse:[&>span]:items-center">
                            <RuntimeChip runtime={site.runtime} builtWith={site.built_with} className="text-[11.5px]" />
                            {site.server_name && (
                                <span className="inline-flex max-w-full min-w-0 max-lg:flex-wrap items-center gap-1.5">
                                    {site.server_id ? (
                                        <Link
                                            href={`/servers/${site.server_id}`}
                                            className="tap-compact inline-flex items-center text-fg-2 pointer-coarse:-my-1.5 pointer-coarse:py-1.5 hover:text-accent-fg hover:underline"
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
                                    {site.status === 'up' ? 'serving' : 'current'}
                                    <Ident
                                        kind="sha"
                                        value={site.release_sha}
                                        display={
                                            shortSha(site.release_sha) +
                                            (site.release_id && site.repeated_releases?.includes(site.release_id)
                                                ? ` #${site.release_id}`
                                                : '')
                                        }
                                        repo={site.repository}
                                        href={liveDeploy && `/deployments/${liveDeploy.id}`}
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
                    </div>
                }
                // On a phone these stay at the bottom of the screen. Beside backups, "Roll back" would read as one of data.
                actionsClassName={
                    dirty || openTab === 'backups'
                        ? 'max-lg:hidden'
                        : canDeploy && !beforeFirst
                          ? 'site-actions'
                          : undefined
                }
                actions={
                    <>
                        {canDeploy && !beforeFirst && (
                            <>
                                <span
                                    className="grid max-sm:flex-1"
                                    tabIndex={rollback_target ? undefined : 0}
                                    title={!rollback_target ? 'No previous healthy release is available.' : undefined}
                                >
                                    <Button
                                        variant="default"
                                        icon="rollback"
                                        disabled={!rollback_target || deploying || environmentPending || busy}
                                        aria-keyshortcuts={ariaKeys('r')}
                                        title={
                                            rollback_target
                                                ? withShortcut('Roll back', 'r')
                                                : 'No previous healthy release is available.'
                                        }
                                        onClick={() => setRollback(rollback_target)}
                                    >
                                        Roll back
                                    </Button>
                                </span>
                                <Button
                                    // One primary button a page: the banner's step comes first.
                                    variant={story?.step && openTab === 'overview' ? 'default' : 'primary'}
                                    icon="rocket"
                                    title={withShortcut('Deploy now', 'd')}
                                    aria-keyshortcuts={ariaKeys('d')}
                                    onClick={() => previewDeploy(site.id)}
                                    loading={deploying}
                                    loadingText="Deploying…"
                                    disabled={busy || environmentPending || setupBusy || !setUp}
                                    className="max-sm:order-last"
                                >
                                    Deploy now
                                </Button>
                            </>
                        )}
                    </>
                }
            />

            {story && (
                <SiteStoryBanner
                    story={story}
                    siteId={site.id}
                    thin={openTab !== 'overview'}
                    // #224, part 2: `said` takes the last line of the app's own log here, once the deploy engine keeps it.
                    onRollback={() => setRollback(rollback_target)}
                    onRestartWeb={() => setRestartAsk('web')}
                    onAppLog={() => {
                        setLogSource('web');
                        setTab('logs');
                    }}
                    meta={
                        outage && (
                            <>
                                Went down <Time at={outage.since} />. <Who outage={outage} />
                            </>
                        )
                    }
                >
                    {outage && can_deploy && <Reaction outage={outage} quiet />}
                </SiteStoryBanner>
            )}

            {site.removal_error && (
                <Banner
                    tone="danger"
                    role="alert"
                    title="Site deletion failed"
                    actions={
                        canManage &&
                        canRemove && (
                            <RemoveSite
                                site={site}
                                database={database_choice}
                                databaseHost={database_host}
                                access={ssh_access}
                            />
                        )
                    }
                >
                    {site.removal_error}
                </Banner>
            )}

            {!canDeploy && (
                <Banner tone="info">
                    You can look around, but your role can’t deploy, roll back or restart this site. Ask an owner or
                    admin for deploy rights.
                </Banner>
            )}

            <FormAlert title="Couldn’t do that" messages={actionMessages} />

            {setupStatus !== 'ok' && (
                <SetupBanner
                    stage={setup_stage}
                    php={site.php_version}
                    output={setup_php}
                    hasDatabase={database_choice !== 'none'}
                    status={setupStatus}
                    error={site.setup_error}
                    serverName={site.server_name}
                    serverId={site.server_id}
                    serverStatus={site.server_status}
                    update={Boolean(site.release_id)}
                    busy={settingUp}
                    actionError={setupError ?? pageErrors?.setup ?? pageErrors?.operation}
                    onRetry={runSetup}
                    databaseHost={database_host}
                    canManage={canManage}
                />
            )}

            <SiteTabs tab={openTab} onTab={setTab} releases={deployments.length} />

            <div
                role="tabpanel"
                id="site-panel"
                aria-labelledby={`site-tab-${openTab}`}
                className="flex min-w-0 flex-col gap-3.5"
            >
                {tab === 'deployments' ? (
                    <section aria-labelledby="deploys-title" className="flex flex-col">
                        <h2 id="deploys-title" className="sr-only">
                            Deployments
                        </h2>
                        {deployments.length === 0 ? (
                            emptyDeploys
                        ) : (
                            <ReleaseLineage
                                deployments={deployments}
                                liveRelease={site.release_id}
                                repeated={site.repeated_releases}
                                repo={site.repository}
                            />
                        )}
                    </section>
                ) : tab === 'logs' ? (
                    <LogsPanel
                        key={site.id}
                        siteId={site.id}
                        name={site.name}
                        source={logSource}
                        streams={live_logs}
                        onSourceChange={setLogSource}
                    />
                ) : tab === 'environment' ? (
                    <EnvironmentPanel
                        remoteDatabase={database_choice === 'server'}
                        site={site}
                        keys={env_keys}
                        plain={env_plain}
                        storage={storage_connections}
                        can_manage={can_manage}
                    />
                ) : tab === 'database' ? (
                    database_choice === 'none' ? (
                        <Card>
                            <CardHeader title="No database" description="This site has no managed database." />
                        </Card>
                    ) : (
                        <DatabasePanel siteId={site.id} database={database} access={ssh_access} host={database_host} />
                    )
                ) : tab === 'backups' ? (
                    <BackupsPanel
                        key={site.id}
                        siteId={site.id}
                        siteName={site.name}
                        ready={setupStatus === 'ok' || Boolean(site.release_id)}
                        backups={backups}
                    />
                ) : tab === 'queue' ? (
                    <QueuePanel
                        site={site}
                        status={queue_status}
                        canDeploy={canDeploy}
                        worker={daemons.find((daemon) => daemon.kind === 'worker')}
                        states={worker_states}
                    />
                ) : tab === 'settings' ? (
                    <FormLayout
                        aside={
                            <Context icon="settings" title="Current configuration">
                                <p>
                                    {site.domain} · {site.server_name}
                                </p>
                                <p>
                                    {site.repository} · {site.branch}
                                </p>
                                <p>
                                    A new domain{site.port ? ', port' : ''} or number of workers updates the server
                                    right away.
                                </p>
                            </Context>
                        }
                    >
                        <SiteDomainsCard site={site} domains={domains} canManage={canManage} />
                        <SiteRunsCard site={site} php={php} canManage={canManage} />
                        <SiteSettingsCard
                            onDirty={setDirty}
                            site={site}
                            canManage={canManage}
                            workerUnit={daemons.find((daemon) => daemon.kind === 'worker')?.unit_name}
                        />
                        {ssh_access && <SshAccessCard siteId={site.id} access={ssh_access} canManage={canManage} />}
                        {!site.removal_error && canManage && canRemove && (
                            <Card as="section" className="p-4 text-ui">
                                <RemoveSite
                                    site={site}
                                    database={database_choice}
                                    databaseHost={database_host}
                                    access={ssh_access}
                                />
                            </Card>
                        )}
                    </FormLayout>
                ) : beforeFirst ? (
                    <FirstDeploy
                        site={site}
                        keys={env_keys.length}
                        canManage={canManage}
                        canDeploy={canDeploy}
                        onEnvironment={() => setTab('environment')}
                        onDeploy={() => previewDeploy(site.id)}
                    />
                ) : (
                    <>
                        <div className="grid grid-cols-1 items-stretch gap-3.5 lg:grid-cols-[minmax(0,1fr)_auto]">
                            <HealthStrip
                                pulse={checks}
                                path={site.health_path ?? '/up'}
                                tall={uptime_days.length > 0}
                            />
                            {uptime_days.length > 0 && (
                                <Card as="section" aria-labelledby="uptime-title" className="px-4 pt-3.5 pb-3.5">
                                    <div className="mb-3 flex flex-wrap items-baseline gap-x-2.5">
                                        <h2 id="uptime-title" className="text-title">
                                            Uptime
                                        </h2>
                                        <span className="text-[12px] text-fg-muted">
                                            {plural(uptime_days.length, 'day')} (UTC)
                                        </span>
                                        {(status_page || canManage) && (
                                            <Link
                                                href={
                                                    status_page
                                                        ? `/status-pages/${status_page}`
                                                        : `/status-pages/create?site=${site.id}`
                                                }
                                                className="ml-auto text-[12px] text-accent-fg hover:underline"
                                            >
                                                {status_page ? 'Status page' : 'Create a status page'}
                                            </Link>
                                        )}
                                    </div>
                                    <Heatmap
                                        days={uptime_days}
                                        label={`Daily uptime for the last ${plural(uptime_days.length, 'day')} (UTC)`}
                                    />
                                    {outage && incident_page && (
                                        <div className="mt-3 flex justify-end">
                                            <Button
                                                size="sm"
                                                variant="default"
                                                href={`/status-pages/${incident_page}?tell=${site.id}`}
                                            >
                                                Tell visitors
                                            </Button>
                                        </div>
                                    )}
                                </Card>
                            )}
                        </div>

                        <SiteKpis
                            pulse={pulse}
                            latest={latest}
                            liveDeploy={liveDeploy}
                            sha={site.release_sha}
                            unknown={site.release_unknown}
                        />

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
                                                <StatusPill tone={deploymentLook(latest).tone}>
                                                    {deploymentLook(latest).label}
                                                </StatusPill>
                                            }
                                        />
                                        <StepTimeline steps={latest_steps} deploymentId={latest.id} />
                                    </Card>
                                )}
                                <section aria-labelledby="deploys-title">
                                    {deployments.length === 0 ? (
                                        <>
                                            <h2 id="deploys-title" className="sr-only">
                                                Releases
                                            </h2>
                                            {emptyDeploys}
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
                                                liveRelease={site.release_id}
                                                repeated={site.repeated_releases}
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
                                                                {daemon.kind === 'worker' &&
                                                                    (site.workers ?? 1) > 1 && (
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
                                                    {daemon.kind === 'scheduler' &&
                                                        (daemon.checked_at || daemon.stopped_at) && (
                                                            <div className="col-span-2">
                                                                <SchedulerDetail
                                                                    daemon={daemon}
                                                                    onOpenLog={() => {
                                                                        setLogSource('scheduler');
                                                                        setTab('logs');
                                                                    }}
                                                                />
                                                            </div>
                                                        )}
                                                    {canDeploy && restartable(daemon.kind) && (
                                                        <ConfirmButton
                                                            question={`Restart the ${(daemonLabel[daemon.kind] ?? daemon.kind).toLowerCase()}?`}
                                                            description={
                                                                <>
                                                                    Sokmo restarts{' '}
                                                                    <code className={code}>{daemon.unit_name}</code>, so
                                                                    it reads the shared .env again.{' '}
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
                                                                environmentPending ||
                                                                setupStatus !== 'ok' ||
                                                                (restarting !== null && restarting !== daemon.kind)
                                                            }
                                                            srLabel={daemon.unit_name}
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
                                        <div className="flex flex-col gap-2 border-t border-line-muted px-4 py-3">
                                            <p className="text-xs leading-normal text-fg-muted">
                                                Reapply the current service units and Caddy configuration.
                                            </p>
                                            <FormAlert messages={[setupError, pageErrors?.setup]} />
                                            <Button
                                                variant="default"
                                                size="sm"
                                                icon="settings"
                                                onClick={() => runSetup()}
                                                loading={settingUp}
                                                loadingText="Starting…"
                                                className="self-end"
                                            >
                                                Run setup again
                                            </Button>
                                        </div>
                                    )}
                                </Card>
                                {checks.length > 0 && (
                                    <AnswerTimes
                                        path={site.health_path ?? '/up'}
                                        pulse={pulse}
                                        deployments={deployments}
                                        day={answers_day}
                                        week={answers_week}
                                        month={answers_month}
                                        view={answerView}
                                    />
                                )}
                            </div>
                        </div>
                    </>
                )}
            </div>

            <Dialog
                open={restartAsk !== null}
                locked={restarting !== null}
                onClose={() => setRestartAsk(null)}
                title={restartWords[lastAsk.current].question}
                description={site.domain}
            >
                <p className="text-ui">
                    Sokmo restarts {restartWords[lastAsk.current].what}, so it reads the shared .env again.{' '}
                    {restartWords[lastAsk.current].effect}
                </p>
                <ActionBar cancel={() => setRestartAsk(null)} busy={restarting !== null} focusCancel>
                    <Button
                        variant="destructive"
                        icon="restart"
                        loading={restarting !== null}
                        loadingText="Restarting…"
                        onClick={() => {
                            // Its result, and any error, show under Processes.
                            setTab('overview');
                            restart(lastAsk.current);
                        }}
                    >
                        Restart
                    </Button>
                </ActionBar>
            </Dialog>

            <Dialog
                open={Boolean(rollback)}
                locked={busy}
                onClose={() => setRollback(null)}
                title={`Roll ${site.name} back?`}
                description={site.domain}
            >
                <div className="grid gap-2 text-ui [overflow-wrap:anywhere]">
                    <p>
                        Restore {rollback?.message} on {site.server_name}
                    </p>
                    <code className="select-all rounded-md bg-sunken p-2 text-xs">
                        {rollback?.sha}
                        {rollback &&
                            site.repeated_releases?.includes(rollback.release_id) &&
                            ` #${rollback.release_id}`}
                    </code>
                    {rollback?.built_with && <p className="text-fg-muted">Built with {rollback.built_with}</p>}
                    <p>Processes restart. Database migrations stay in place.</p>
                </div>
                <ActionBar cancel={() => setRollback(null)} busy={busy} focusCancel>
                    <Button variant="destructive" icon="rollback" loading={busy} onClick={restore}>
                        Roll back
                    </Button>
                </ActionBar>
            </Dialog>
        </>
    );
}

const siteTabs = [
    'overview',
    'deployments',
    'logs',
    'environment',
    'database',
    'backups',
    'queue',
    'settings',
] as const;
type SiteTab = (typeof siteTabs)[number];

/** The active tab is kept in the URL (?tab=). */
function SiteTabs({ tab, onTab, releases }: { tab: SiteTab; onTab: (tab: SiteTab) => void; releases: number }) {
    const tabs: Array<{ value: SiteTab; label: string; count?: number; keys?: string }> = [
        { value: 'overview', label: 'Overview' },
        { value: 'deployments', label: 'Deployments', count: releases },
        { value: 'logs', label: 'Logs' },
        { value: 'environment', label: 'Environment', keys: 'e' },
        { value: 'database', label: 'Database' },
        { value: 'backups', label: 'Backups' },
        { value: 'queue', label: 'Queue' },
        { value: 'settings', label: 'Settings' },
    ];
    const base =
        'tap-compact focus-inset relative -mb-px flex h-10 max-lg:h-[46px] pointer-coarse:h-[46px] max-lg:min-w-11! shrink-0 items-center justify-center gap-1.5 border-b-2 px-1 text-[12.5px] whitespace-nowrap transition-colors duration-[120ms]';
    const row = useRef<HTMLDivElement>(null);
    const roving = useRovingFocus(tab);
    // On a phone the row scrolls sideways: keep the open tab in view, also when the page opens on it.
    useEffect(() => {
        const active = row.current?.querySelector<HTMLElement>('[aria-selected="true"]');
        if (!active || !row.current) return;
        const { left, right } = active.getBoundingClientRect();
        const box = row.current.getBoundingClientRect();
        if (left < box.left || right > box.right) {
            row.current.scrollTo({
                left: row.current.scrollLeft + (left - box.left) - (box.width - (right - left)) / 2,
                behavior: window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth',
            });
        }
    }, [tab]);
    return (
        // On narrow screens the tabs scroll sideways.
        <div
            ref={row}
            {...roving.row}
            role="tablist"
            aria-label="Site sections"
            className="-mx-3.5 flex gap-5 overflow-x-auto border-b border-line px-3.5 [scrollbar-width:none] sm:mx-0 sm:px-0"
        >
            {tabs.map((t) => (
                <button
                    key={t.value}
                    {...roving.item(t.value)}
                    type="button"
                    role="tab"
                    id={`site-tab-${t.value}`}
                    aria-selected={tab === t.value}
                    aria-controls="site-panel"
                    onClick={() => onTab(t.value)}
                    className={cn(
                        base,
                        tab === t.value
                            ? 'border-accent-fg font-medium text-fg'
                            : 'border-transparent text-fg-muted hover:text-fg',
                    )}
                >
                    <span className="trim-text">{t.label}</span>
                    {t.count !== undefined && t.count > 0 && (
                        <span className="trim-text num text-[11px] text-fg-subtle">{t.count}</span>
                    )}
                </button>
            ))}
        </div>
    );
}

// The newest 20, so the heads do not sort: a sort would leave out the older ones.
const releaseColumns: Array<Column<DeploymentRow>> = [
    { key: 'release', label: 'Release', width: '5rem' },
    { key: 'status', label: 'Status', width: '7rem' },
    { key: 'commit', label: 'Commit', width: 'minmax(0, 1fr)' },
    { key: 'when', label: 'When', width: '3.5rem', align: 'right' },
];

/**
 * The site's releases, newest on top, as E's rows: the sha, a state pill,
 * the commit message with who shipped it, and when. Rows sit flush with the
 * card; the serving release gets a 2px accent bar on the card's left edge and
 * its Serving pill, nothing louder. A release that was rolled back is struck
 * through.
 */
function ReleaseLineage({
    deployments,
    liveRelease,
    repeated,
}: {
    deployments: SiteShowPageProps['deployments'];
    liveRelease?: number | null;
    repeated?: number[];
    repo?: string | null;
}) {
    const liveId = deployments.find(
        (d) => (d.status === 'succeeded' || d.status === 'failed') && liveRelease === d.release_id,
    )?.id;
    const looks = deployments.map((deployment) => releaseLook(deployment, deployment.id === liveId));
    const changed = useChangedKeys(Object.fromEntries(deployments.map(({ id }, i) => [id, looks[i].word])));
    const list = useListMotion<HTMLDivElement>(deployments.map(({ id }) => id));
    return (
        <div ref={list} className="relative">
            <DataTable label="Releases" columns={releaseColumns} stack="36rem">
                {deployments.map((deployment, index) => {
                    const { state, word, note, tone } = looks[index];
                    return (
                        <Row
                            key={deployment.id}
                            data-item={deployment.id}
                            className={cn(
                                'items-center gap-y-1 py-2.5 transition-colors duration-[120ms] hover:bg-hover',
                                '@max-[36rem]:grid @max-[36rem]:grid-cols-[auto_minmax(0,1fr)_auto]',
                                columnsFrom['36rem'],
                                state === 'live' && 'bg-subtle shadow-[inset_2px_0_0_var(--color-accent-fg)]',
                            )}
                        >
                            <Cell head title={deployment.sha} className="font-mono text-[12px] font-medium text-fg">
                                {shortSha(deployment.sha)}
                                {deployment.release_id && repeated?.includes(deployment.release_id) && (
                                    <small className="block text-fg-muted">#{deployment.release_id}</small>
                                )}
                            </Cell>
                            <Cell className="flex flex-col items-start gap-0.5">
                                <span
                                    className={cn(
                                        'ui-flash relative rounded-full',
                                        changed.has(deployment.id) && 'ui-changed',
                                    )}
                                >
                                    <StatusPill tone={tone}>{word}</StatusPill>
                                </span>
                                {note && <span className="px-2 text-[11px] text-danger-fg">{note}</span>}
                            </Cell>
                            <Cell className="@max-[36rem]:col-span-full @max-[36rem]:row-start-2">
                                <Link
                                    href={`/deployments/${deployment.id}`}
                                    className={cn(
                                        'stretch-link block text-[12.5px] [overflow-wrap:anywhere] @min-[36rem]:line-clamp-2',
                                        state === 'rolled-back' ? 'text-fg-muted line-through' : 'text-fg',
                                    )}
                                    title={deployment.message}
                                >
                                    {deployment.message}
                                </Link>
                                <small className="block font-mono text-[11px] text-fg-subtle">
                                    {byWhom(deployment.trigger, deployment.actor)}
                                    {deployment.duration_ms !== null &&
                                        deployment.duration_ms !== undefined &&
                                        ` · ${formatDuration(deployment.duration_ms)}`}
                                </small>
                            </Cell>
                            <Cell className="num text-right text-[11px] text-fg-subtle @max-[36rem]:col-start-3 @max-[36rem]:row-start-1">
                                <Time at={deployment.created_at} mode="short" />
                            </Cell>
                        </Row>
                    );
                })}
            </DataTable>
        </div>
    );
}

/** The name, port, workers and queues, saved with PUT /sites/{site}. */
function SiteSettingsCard({
    onDirty,
    site,
    workerUnit,
    canManage,
}: {
    site: SiteDetail;
    onDirty: (dirty: boolean) => void;
    workerUnit?: string;
    canManage: boolean;
}) {
    type Settings = WorkerSettingsValue & { name: string; project_id?: PublicId; port: number | '' };
    const { projects = [] } = usePage().props;
    const initial: Settings = {
        name: site.name,
        project_id: site.project_id,
        port: site.port ?? '',
        workers: site.workers ?? 1,
        queues: site.queues ?? [],
    };
    const form = useForm<Settings>(initial);
    useLayoutEffect(() => {
        onDirty(form.isDirty || form.processing);
        return () => onDirty(false);
    }, [form.isDirty, form.processing, onDirty]);
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const errors = form.errors as Record<string, string | undefined>;

    function change(next: WorkerSettingsValue) {
        // A field the user changes loses its old server errors, including `queues.3`.
        const changed = (Object.keys(next) as Array<keyof WorkerSettingsValue>).filter(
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
                title="Site settings"
                icon="settings"
                description={`Name, ${site.port ? 'port, ' : ''}queue workers and their queues.`}
            />
            <form ref={formRef} onSubmit={submit} noValidate className="flex flex-col">
                <fieldset disabled={!canManage} className="flex min-w-0 flex-col gap-6 p-4">
                    <legend className="sr-only">Site settings</legend>
                    <SiteNameField
                        value={form.data.name}
                        hint={
                            <>
                                <span className="block font-mono text-fg-2 [overflow-wrap:anywhere]">
                                    Folder {site.base_dir} · units {site.slug}-*
                                </span>
                                Renaming keeps this folder and these units. Use 2–40 lowercase letters, digits or single
                                hyphens. Start with a letter and end with a letter or digit.
                            </>
                        }
                        error={form.errors.name}
                        onChange={(value) => {
                            form.clearErrors('name');
                            form.setData('name', value);
                        }}
                    />
                    {projects.length > 1 && (
                        <Field label="Project" error={errors.project_id}>
                            {({ id, describedBy, invalid }) => (
                                <Picker
                                    label="Project"
                                    id={id}
                                    describedBy={describedBy}
                                    invalid={invalid}
                                    value={form.data.project_id}
                                    searchPlaceholder="Find a project"
                                    options={named(projects)}
                                    onChange={(project) => {
                                        form.clearErrors('project_id');
                                        form.setData('project_id', project);
                                    }}
                                />
                            )}
                        </Field>
                    )}
                    {site.port !== undefined && (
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
                    )}
                    <WorkerFields
                        value={form.data}
                        onChange={change}
                        errors={errors}
                        disabled={form.processing || !canManage}
                        workerUnit={workerUnit}
                    />
                    <FormAlert messages={[errors.domain]} />
                </fieldset>
                {canManage ? (
                    form.isDirty || form.processing ? (
                        <ActionBar
                            sticky
                            cancel={() => {
                                form.reset();
                                form.clearErrors();
                            }}
                            busy={form.processing}
                        >
                            <Button type="submit" loading={form.processing} loadingText="Saving…">
                                Save {plural(changedCount, 'change')}
                            </Button>
                        </ActionBar>
                    ) : (
                        <p className="border-t border-line-muted px-4 py-3 text-meta text-fg-muted">
                            No unsaved changes.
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
    hasDatabase: boolean;
    /** The version of a Laravel PHP site, and what its installation says. */
    php?: string;
    output: OutputLine[];
    stage?: string | null;
    status: 'pending' | 'running' | 'failed';
    error?: string | null;
    serverName?: string;
    serverId?: string;
    serverStatus?: SiteDetail['server_status'];
    /** The site already runs: this setup only brings new settings to the server. */
    update: boolean;
    busy: boolean;
    actionError?: string | null;
    onRetry: (restartHost?: string) => void;
    databaseHost: SiteShowPageProps['database_host'];
    canManage: boolean;
}

/** Where the site's units, Caddy block, timer and database are, until they are all on the server. */
function SetupBanner({
    hasDatabase,
    php,
    output,
    stage,
    status,
    error,
    serverName,
    serverId,
    serverStatus,
    update,
    busy,
    actionError,
    onRetry,
    databaseHost,
    canManage,
}: SetupBannerProps) {
    const failed = status === 'failed';
    const stages = [
        ['connect', 'Connect to the server'],
        ...(php ? [['php', `Install PHP ${php}`]] : []),
        ['account', 'Prepare the site account'],
        ...(hasDatabase ? [['database', 'Prepare the database']] : []),
        ['files', 'Configure site files and services'],
        ['environment', 'Sync environment variables'],
    ];
    const active = stages.findIndex(([key]) => key === stage);
    const items: ChecklistItem[] =
        active < 0 && status !== 'pending'
            ? [{ key: 'setup', label: 'Set up the site', state: status }]
            : stages.map(([key, label], i) => ({
                  key,
                  label,
                  state: i < active ? 'ok' : i === active ? status : failed ? 'skipped' : 'pending',
              }));
    const hostKey = failed && isHostKeyMismatch(error);
    const on = serverName ? ` on ${serverName}` : '';
    const server = serverName ?? 'the server';
    const waiting =
        serverStatus === 'ready' || serverStatus === undefined
            ? {
                  title: 'The site setup is in the queue',
                  text: 'It normally starts within seconds. If it stays here, the panel’s own worker (sokmo-worker) may not be running.',
              }
            : serverStatus === 'failed'
              ? {
                    title: `The setup of ${server} failed`,
                    text: 'Fix the server first. The site setup then starts by itself.',
                    link: true,
                }
              : serverStatus === 'waiting'
                ? {
                      title: `${server} is not connected yet`,
                      text: 'Connect the server first. The site setup then starts by itself.',
                      link: true,
                  }
                : {
                      title: `Waiting for ${server}`,
                      text: 'The server is still being set up. The site setup then starts by itself.',
                      link: true,
                  };
    return (
        <Card
            as="section"
            aria-labelledby="site-setup-title"
            tone={failed ? 'danger' : 'subtle'}
            className="flex items-start gap-3 px-4 py-3.5"
        >
            <div className="flex min-w-0 flex-1 flex-col gap-2" aria-live="polite">
                <h2 id="site-setup-title" className="text-sm font-semibold">
                    {failed
                        ? update
                            ? 'The update on the server failed'
                            : 'The site setup failed'
                        : status === 'running'
                          ? update
                              ? `Updating the site${on}`
                              : `Setting the site up${on}`
                          : waiting.title}
                </h2>
                {status === 'pending' && <p className="text-ui text-fg-muted">{waiting.text}</p>}
                {status === 'pending' && waiting.link && serverId && (
                    <Button size="sm" variant="default" href={`/servers/${serverId}`} className="self-end">
                        Open {server}
                    </Button>
                )}
                {status !== 'pending' && <StepChecklist className="-mx-4" items={items} />}
                {status !== 'pending' && output.length > 0 && (
                    <OutputLines lines={output} live={stage === 'php' && !failed} open={stage === 'php'} />
                )}
                {failed && error && (
                    <pre
                        tabIndex={0}
                        className="max-h-56 overflow-auto rounded-md border border-code-line bg-code px-3 py-2.5 font-mono text-xs leading-relaxed whitespace-pre-wrap text-code-fg [overflow-wrap:anywhere]"
                    >
                        <OutputText text={error} />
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
                        <div className="flex w-full flex-wrap justify-end gap-2">
                            {canManage && databaseHost?.restart_required ? (
                                <RestartPostgresButton
                                    serverName={databaseHost.name}
                                    retry
                                    busy={busy}
                                    onConfirm={() => onRetry(databaseHost.id)}
                                />
                            ) : canManage ? (
                                <Button
                                    icon="restart"
                                    variant={hostKey ? 'default' : 'primary'}
                                    onClick={() => onRetry()}
                                    loading={busy}
                                    loadingText="Retrying…"
                                >
                                    Retry setup
                                </Button>
                            ) : (
                                <p className="text-xs text-fg-muted">An owner or admin can retry the setup.</p>
                            )}
                            {hostKey && serverId && (
                                <Button href={`/servers/${serverId}#host-key`} icon="firewall">
                                    Check the host key
                                </Button>
                            )}
                        </div>
                    </div>
                )}
            </div>
        </Card>
    );
}

// ---------------------------------------------------------------- E site page parts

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
function HealthStrip({ pulse, path, tall = false }: { pulse: ChartCheck[]; path: string; tall?: boolean }) {
    const checks = pulse.slice(-60);
    const times = goodTimes(checks);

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
                            p50 <b className="font-medium text-fg">{formatLatency(p50)}</b>
                        </span>
                    )}
                    {p95 !== null && (
                        <span>
                            p95 <b className="font-medium text-fg">{formatLatency(p95)}</b>
                        </span>
                    )}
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
                    label={`Health checks: ${good} of ${checks.length} answered ok; p95 ${p95 === null ? 'not known' : formatLatency(p95)}`}
                    format={formatLatency}
                    data={checks.map((check) => ({
                        id: check.checked_at,
                        label: String(check.status_code),
                        detail: `${path} · ${check.status_code || 'No answer'} · ${formatTime(check.checked_at)}`,
                        deploy: check.deploy,
                        parts: [
                            {
                                value: check.response_ms ?? 0,
                                tone: ok(check) ? 'ok' : 'bad',
                                name: ok(check) ? 'OK' : 'Failed',
                                display: check.response_ms == null ? 'time not known' : undefined,
                            },
                        ],
                        fullHeight: !ok(check),
                    }))}
                    axis={[
                        formatTime(checks[0]?.checked_at),
                        checks.some((c) => c.deploy) ? 'Ticks mark deploys' : '',
                        formatTime(checks.at(-1)?.checked_at),
                    ]}
                />
            )}
        </Card>
    );
}

function SiteKpis({
    pulse,
    latest,
    liveDeploy,
    sha,
    unknown,
}: {
    pulse: HealthCheck[];
    latest?: DeploymentRow;
    liveDeploy?: DeploymentRow;
    unknown?: boolean;
    sha?: string | null;
}) {
    const times = goodTimes(pulse);
    const p95 = pct(times, 0.95);
    const p50 = pct(times, 0.5);
    const good = pulse.filter(ok).length;
    const share = pulse.length ? (good / pulse.length) * 100 : null;
    const latestLook = latest ? deploymentLook(latest) : null;
    return (
        <section aria-label="Site numbers" className="grid grid-cols-2 gap-2 sm:gap-2.5 lg:grid-cols-4">
            {p95 !== null ? (
                <Kpi
                    label="p95 /up"
                    icon="clock"
                    tone={p95 >= 500 ? 'warn' : 'ok'}
                    {...latencyTile(p95)}
                    foot={p50 !== null ? `p50 ${formatLatency(p50)} · last ${formatNumber(pulse.length)}` : undefined}
                />
            ) : (
                <Kpi label="p95 /up" icon="clock" tone="neutral" value={null} foot="no answers yet" />
            )}
            {share !== null ? (
                <Kpi
                    label="Checks ok"
                    icon="health"
                    tone={share >= 99.9 ? 'ok' : share >= 99 ? 'warn' : 'bad'}
                    value={share}
                    format={(value) => percentDigits(value, 1)}
                    exact={formatPercent(share, 2)}
                    unit="%"
                    foot={`${formatNumber(pulse.length - good)} failed · last ${formatNumber(pulse.length)}`}
                />
            ) : (
                <Kpi label="Checks ok" icon="health" tone="neutral" value={null} foot="no checks yet" />
            )}
            {latest && latestLook ? (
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
                    value={<Time at={latest.created_at} />}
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
                value={sha ? shortSha(sha) : unknown ? 'unknown' : 'none'}
                foot={
                    liveDeploy ? (
                        <Time at={liveDeploy.created_at} mode="date" prefix="serving since " />
                    ) : sha ? (
                        'current'
                    ) : (
                        ''
                    )
                }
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
                format={formatDuration}
                data={timed.map((d) => ({
                    id: d.id,
                    label: shortSha(d.sha),
                    detail: `${shortSha(d.sha)} · ${deploymentLook(d).label}`,
                    parts: [
                        {
                            value: d.duration_ms ?? 0,
                            tone:
                                d.status === 'succeeded'
                                    ? ('neutral' as const)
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

function RemoveSite({
    site,
    database,
    databaseHost,
    access,
}: {
    site: SiteDetail;
    database: SiteShowPageProps['database_choice'];
    databaseHost: SiteShowPageProps['database_host'];
    access: SiteShowPageProps['ssh_access'];
}) {
    const gone = site.server_unreachable;
    const [open, setOpen] = useState(false);
    const form = useForm({ confirmation: '', drop_database: false });
    const confirmed = form.data.confirmation === site.name;
    const error = form.errors.confirmation ?? form.errors.drop_database;
    const domains = [site.domain, ...(site.aliases ?? []), ...(site.redirects ?? []), site.www_redirect_from].filter(
        Boolean,
    );
    function close() {
        setOpen(false);
        form.reset();
        form.clearErrors();
    }
    function submit(event: FormEvent) {
        event.preventDefault();
        if (!confirmed || form.processing) return;
        form.clearErrors();
        form.delete('/sites/' + site.id, {
            onSuccess: close,
            onNetworkError: () => {
                form.setError('confirmation', 'Connection lost. Check the site before retrying.');
                return false;
            },
            onHttpException: () => {
                form.setError('confirmation', 'Could not confirm removal. Reload the site to check its status.');
                return false;
            },
        });
    }
    return (
        <>
            <Button variant="danger" onClick={() => setOpen(true)}>
                {site.removal_error ? 'Retry deletion' : 'Delete site'}
            </Button>
            <Dialog
                open={open}
                locked={form.processing}
                onClose={close}
                title={`Delete ${site.name}?`}
                description="This cannot be undone. Sokmo will not make a backup."
            >
                <form className="grid gap-3 [overflow-wrap:anywhere]" onSubmit={submit} aria-busy={form.processing}>
                    {gone ? (
                        <p>
                            {site.server_name ?? 'Its server'} does not answer, so only the record in Sokmo goes, with
                            its history. If the server still runs, the site, its files and any database on it stay
                            there.
                        </p>
                    ) : (
                        <ul className="list-disc space-y-1 pl-4">
                            <li>Stop and remove the web service, workers, scheduler and timer.</li>
                            <li>Remove Caddy routes for {domains.join(', ')}. DNS records stay unchanged.</li>
                            <li>
                                Delete <code className={code}>{site.base_dir}</code>, including releases, shared
                                storage, .env and any database CA file.
                            </li>
                            <li>
                                Remove this site’s SSH grants, firewall rules, port reservation
                                {site.port && ` (${site.port})`}, saved configuration, deployment and uptime history.
                            </li>
                            {access && (
                                <li>
                                    {access.shared_sites.length
                                        ? `Keep the Unix account ${access.user}, home and SSH access shared with ${access.shared_sites.join(', ')}.`
                                        : `Delete the Unix user ${access.user}, its group and everything in /home/${access.user}.`}
                                </li>
                            )}
                        </ul>
                    )}
                    {databaseHost?.unreachable && (
                        <p>{databaseHost.name} does not answer, so the database and its user stay on that server.</p>
                    )}
                    {gone && databaseHost && !databaseHost.unreachable && (
                        <p>Sokmo closes this site’s access on {databaseHost.name}. The database stays there.</p>
                    )}
                    {!gone && !databaseHost?.unreachable && (database === 'local' || database === 'server') && (
                        // No safe dump download until the agent supports database exports (#5).
                        <CheckboxCard
                            tone="danger"
                            checked={form.data.drop_database}
                            disabled={form.processing}
                            onCheckedChange={(checked) => form.setData('drop_database', checked)}
                            label="Also delete the database"
                            description={`${form.data.drop_database ? 'Permanently delete' : 'Revoke access and keep'} the ${
                                database === 'local' ? 'local' : 'remote'
                            } PostgreSQL database and role.`}
                        />
                    )}
                    <Field label={`Type ${site.name} to confirm`}>
                        {({ id }) => (
                            <TextInput
                                id={id}
                                data-autofocus
                                value={form.data.confirmation}
                                autoComplete="off"
                                disabled={form.processing}
                                onChange={(event) => form.setData('confirmation', event.target.value)}
                            />
                        )}
                    </Field>
                    {form.processing ? (
                        <p role="status">Removing site…{!gone && ' This may take several minutes.'}</p>
                    ) : (
                        <FormAlert messages={[error]} />
                    )}
                    <ActionBar cancel={close} busy={form.processing}>
                        <Button
                            type="submit"
                            variant="destructive"
                            disabled={!confirmed || form.processing}
                            loading={form.processing}
                            loadingText="Removing…"
                        >
                            {error ? 'Retry deletion' : 'Delete site'}
                        </Button>
                    </ActionBar>
                </form>
            </Dialog>
        </>
    );
}
