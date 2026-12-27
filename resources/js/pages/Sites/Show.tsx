import { firstLine } from '@/lib/commit';
import { markDeploys, passed as ok, type ChartCheck } from '@/lib/health';
import { FormLayout, Context } from '@/layouts/FormLayout';
import { ActionBar } from '@/components/ActionBar';
import { Link, router, useForm, usePage } from '@inertiajs/react';
import { ExternalLink, GitHub, Server } from '@/components/icons';
import { SiteMark } from '@/components/SiteMark';
import {
    useCallback,
    useLayoutEffect,
    useEffect,
    useMemo,
    useRef,
    useState,
    type FormEvent,
    type ReactNode,
} from 'react';

import { ConfirmButton, RestartDatabaseButton } from '@/components/Actions';
import { StatusPill } from '@/components/Badge';
import { Reaction, WentDown, Who } from '@/components/notifications/Outages';
import { AnswerTimes, useAnswerRange } from '@/components/AnswerTimes';
import { Bars, Heatmap } from '@/components/charts';
import { StepTimeline } from '@/components/deploy/StepTimeline';
import { PartMark, RuntimeChip, RuntimeMark } from '@/components/icons/Chips';
import { Kpi, latencyTile } from '@/components/Kpi';
import { Button } from '@/components/Button';
import { Card, CardBody, CardHeader } from '@/components/Card';
import { Field, TextInput } from '@/components/Field';
import { Cell, columnsFrom, DataTable, Row, type Column } from '@/components/DataTable';
import { Dialog } from '@/components/Dialog';
import { previewDeploy } from '@/components/deploy/DeployDialog';
import { RollbackDialog } from '@/components/deploy/RollbackDialog';
import { Ident } from '@/components/Ident';
import { Time } from '@/components/Time';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { FirstDeploy } from '@/components/FirstDeploy';
import { AppNews, RanOut } from '@/components/AppNews';
import { Banner, FormAlert } from '@/components/FormAlert';
import { PageHeader } from '@/components/PageHeader';
import { Menu } from '@/components/Menu';
import { PartPicker } from '@/components/PartPicker';
import { DetailsToggle, SettingRow } from '@/components/PhoneRows';
import { OutputText } from '@/components/deploy/OutputText';
import { StepChecklist, StepIcon, type ChecklistItem } from '@/components/Steps';
import { SiteDomainsCard } from '@/components/SiteDomains';
import { OutputLines } from '@/components/OutputLines';
import { RemoveSite } from '@/components/RemoveSite';
import { DefaultMark } from '@/components/visitors/DefaultSite';
import { ProtectionPanel } from '@/components/protection/ProtectionPanel';
import { phpWorks } from '@/components/SitePhp';
import { SiteRunsCard } from '@/components/SiteRuns';
import { SiteNameField, WorkerFields, type WorkerSettingsValue } from '@/components/SiteSettingsFields';
import { SiteStoryBanner } from '@/components/SiteStoryBanner';
import { StatusMark } from '@/components/StatusLed';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { useHotkey } from '@/hooks/useHotkeys';
import { useChangedKeys } from '@/hooks/useChanges';
import { useListMotion } from '@/hooks/useListMotion';
import { useLivePoll } from '@/hooks/useLivePoll';
import { useOnDemand } from '@/hooks/useOnDemand';
import { useSiteSwitcher } from '@/hooks/useSiteSwitcher';
import { useUrlState } from '@/hooks/useUrlState';
import { useRoomy, useTwoColumns, useWide } from '@/hooks/useWide';
import {
    formatDuration,
    formatLatency,
    shortAgo,
    formatNumber,
    formatPercent,
    formatTime,
    percentDigits,
    plural,
    shortSha,
} from '@/lib/format';
import { deployMarks } from '@/lib/logDigest';
import { ariaKeys, withShortcut } from '@/lib/hotkeys';
import { siteParts, siteTabAsks, siteTabHref, siteTabLabel, siteTabVisit } from '@/lib/siteParts';
import { siteStory } from '@/lib/siteStory';
import { hostKeyServer, isHostKeyMismatch } from '@/lib/hostKey';
import { BackupsPanel, NoBackups } from '@/pages/Sites/Backups';
import { passwordMoves } from '@/components/database/NewPassword';
import { DatabaseFile, DatabasePanel } from '@/pages/Sites/Database';
import { partName } from '@/components/icons/Chips';
import { AppOutputNotice } from '@/components/logs/AppOutputNotice';
import { LogsPanel } from '@/pages/Sites/Logs';
import { PhpPanel } from '@/pages/Sites/Php';
import { QueuePanel, WorkerDetail } from '@/pages/Sites/Queue';
import { EnvironmentPanel } from '@/pages/Sites/Environment';
import { byWhom, deploymentLook, lookFor, processStatus, siteStatus, wentLive, type StatusLook } from '@/lib/status';
import { releaseLook } from '@/components/Release';
import { ReleaseTrack, servingDeploy } from '@/components/ReleaseTrack';
import { SshAccessCard } from '@/components/SshAccessCard';
import { WhatChangedCard } from '@/components/WhatChangedCard';
import { WhatTheAppSays } from '@/components/WhatTheAppSays';
import { WhereItStopsCard } from '@/components/WhereItStopsCard';
import { announce } from '@/lib/announce';
import { asksToSetUp } from '@/lib/arrival';
import { BuildPanel, BuildSummary } from '@/components/build/BuildPanel';
import { protectionLook } from '@/lib/protection';
import { USUAL_QUEUE } from '@/lib/queue';
import { cn } from '@/lib/cn';
import type {
    Daemon,
    DeploymentRow,
    DeploymentStep,
    HealthCheck,
    OutputLine,
    PublicId,
    RestartableDaemon,
    SiteDetail,
} from '@/types/models';
import type { SiteQueue, SiteShowPageProps, SiteTab } from '@/types/pages';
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

/** A process on a phone: whether it runs, and the rest of it in a sheet. */
function ProcessRow({
    daemon,
    site,
    queue,
    restart,
    onOpenLog,
}: {
    daemon: Daemon;
    site: SiteDetail;
    queue: SiteQueue;
    restart: ReactNode;
    onOpenLog: () => void;
}) {
    const { label, tone } = daemonLook(daemon);
    const count = daemon.kind === 'worker' && (site.workers ?? 1) > 1 ? ` ×${site.workers}` : '';
    return (
        <SettingRow
            mark={<StatusMark tone={tone} />}
            name={(daemonLabel[daemon.kind] ?? daemon.kind) + count}
            value={label}
            bad={tone === 'bad'}
            about={
                <span className="inline-flex items-center gap-1.5">
                    <StatusMark tone={tone} />
                    {label}
                    {daemon.kind === 'web' && site.port ? ` on port ${site.port}` : ''}
                </span>
            }
        >
            <Ident kind="unit" value={daemon.unit_name} showCopy className="text-[12.5px] text-fg-2" />
            {daemon.kind === 'worker' && (
                <div className="-ml-[18px]">
                    <WorkerDetail daemon={daemon} site={site} queue={queue} />
                </div>
            )}
            {daemon.kind === 'scheduler' && (daemon.checked_at || daemon.stopped_at) && (
                <div className="-ml-[18px]">
                    <SchedulerDetail daemon={daemon} onOpenLog={onOpenLog} />
                </div>
            )}
            {restart && <div className="flex justify-end">{restart}</div>}
        </SettingRow>
    );
}

/** The steps of a deploy on a phone: those that went well are one line, the others are named. */
function ShortSteps({ steps, deploymentId }: { steps: DeploymentStep[]; deploymentId: string }) {
    const well = steps.filter((step) => step.status === 'ok' && step.key !== 'rollback');
    if (well.length < 2) return <StepTimeline steps={steps} deploymentId={deploymentId} />;
    const next = steps.filter((step) => step.status === 'pending').length;
    const others = steps.filter(
        (step) => !well.includes(step) && step.status !== 'pending' && step.status !== 'skipped',
    );
    const took = well.reduce((sum, step) => sum + (step.duration_ms ?? 0), 0);
    return (
        <>
            <Link
                href={`/deployments/${deploymentId}`}
                className={cn(
                    'focus-inset flex min-h-11 items-center gap-2.5 px-[18px] text-[12.5px] active:bg-hover',
                    others.length > 0 || next > 0 ? '' : 'rounded-b-lg pb-1',
                )}
            >
                <span className="grid size-5 shrink-0 place-items-center">
                    <StepIcon state="ok" size={16} />
                </span>
                <span className="font-medium">{plural(well.length, 'step')} went well</span>
                <span className="nums ml-auto text-[11px] text-fg-muted">{formatDuration(took)}</span>
            </Link>
            {others.length > 0 && <StepTimeline steps={others} deploymentId={deploymentId} />}
            {next > 0 && <p className="px-4 pb-3 pl-[48px] text-[12px] text-fg-muted">{plural(next, 'step')} to go</p>}
        </>
    );
}

/** Errors the deploy and rollback actions can come back with. */
/** The pages about something else than the release. Beside backups, "Roll back" would even read as one of data. */
const ownWork = new Set<SiteTab>(['backups', 'database', 'php', 'protection', 'settings', 'build']);
/** On a phone the bar with Deploy would cover these pages, so there it is in their menu. */
const deployInMenu = new Set<SiteTab>(['environment', 'logs', 'queue']);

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
const buildMoves = (build: SiteShowPageProps['build']) =>
    build?.last[0]?.state === 'running' || build?.last[0]?.state === 'waiting';

const isRestartTarget = (value: string): value is RestartTarget => Object.hasOwn(restartWords, value);

/** Inline code in running text. */
const code = 'rounded-sm bg-hover px-1 py-px font-mono text-meta text-fg';

export default function SitesShow({
    tab,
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
    setup_database,
    php,
    php_values,
    php_extensions,
    ssh_access,
    instead_sites,
    database,
    database_choice,
    database_copy,
    database_copies,
    database_host,
    database_disk,
    database_login_change,
    queue = USUAL_QUEUE,
    queue_status,
    worker_states,
    domains,
    arrival,
    protection,
    build,
    env_keys = [],
    env_plain,
    env_next_build,
    storage_connections = [],
    backups,
    outage,
    database_stopped,
    app_output,
    what_changed,
    where_it_stops,
    failed_build,
    app_news,
    php_limit,
}: SiteShowPageProps) {
    const canManage = can_manage === true;
    const canRemove = ssh_access?.agent || site.server_unreachable;
    const canDeploy = can_deploy === true && !site.removing;
    const roomy = useRoomy();
    const wide = useWide();
    const twoColumns = useTwoColumns();
    const switcher = useSiteSwitcher(site, tab);
    const pageErrors = usePage().props.errors as Record<string, string | undefined> | undefined;
    const [busy, setBusy] = useState(false);
    const [rollback, setRollback] = useState<SiteShowPageProps['rollback_target']>(null);
    const [dirty, setDirty] = useState(false);
    /** On a phone the header has one line of facts, and the others when this is on. */
    const [facts, setFacts] = useState(false);
    const [actionErrors, setActionErrors] = useState<Record<string, string | undefined>>({});
    const [settingUp, setSettingUp] = useState(false);
    const [setupError, setSetupError] = useState<string | null>(null);
    // Until a worker takes the setup, the page still has the state from before.
    const [setupAsked, setSetupAsked] = useState(0);
    const [restarting, setRestarting] = useState<RestartTarget | null>(null);
    const [restartError, setRestartError] = useState<string | null>(null);
    const deploying =
        site.status === 'deploying' || deployments.some((d) => d.status === 'running' || d.status === 'queued');
    const environmentPending = site.environment_status === 'pending';
    const setupStatus = site.setup_status ?? 'ok';
    // Before the first setup ends there is nothing to deploy to. Later a setup only writes new settings.
    const needsSetup = setupStatus === 'ok' && !site.removing && Boolean(database_host?.needs_setup);
    const setUp = (setupStatus === 'ok' && !needsSetup) || Boolean(site.release_id);
    // Until the first deploy a checklist leads, and it holds the only deploy button.
    const beforeFirst = !site.release_id && !site.release_unknown && deployments.length === 0;
    const setupBusy = setupStatus === 'running' || setupStatus === 'pending';

    // Everything a deploy changes: the step list and the kept releases too, and the top bar's
    // fleet summary, so nothing on the page is left showing the deploy as running.
    const movingDomain = domains?.change?.state === 'queued' || domains?.change?.state === 'running';
    const working =
        Boolean(site.removing) ||
        deploying ||
        setupBusy ||
        setupAsked > 0 ||
        site.setup_waiting ||
        environmentPending ||
        movingDomain ||
        phpWorks(php) ||
        passwordMoves(database_login_change);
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
        'setup_database',
        'php',
        'php_values',
        'php_extensions',
        'protection',
        'database_host',
        'database_choice',
        'database_login_change',
        'releases_kept',
        'rollback_target',
        'outage',
        'what_changed',
        'failed_build',
        'app_news',
        'app_output',
        'php_limit',
        'fleet',
    ]);

    useEffect(() => {
        if (setupAsked === 0) return;
        const timer = setTimeout(() => setSetupAsked(0), setupBusy ? 0 : 300_000);
        return () => clearTimeout(timer);
    }, [setupAsked, setupBusy]);

    // The answer to a retry leaves out what a tab reads from the server, and a setup that ends can bring
    // what the tab did not have, such as the logins of the database.
    const readTabAgain = useCallback(() => {
        const only = [...siteTabAsks(tab), ...(tab === 'database' ? ['database', 'database_disk'] : [])];
        if (only.length > 0) router.reload({ only });
    }, [tab]);
    const setupWas = useRef(setupStatus);
    useEffect(() => {
        const was = setupWas.current;
        setupWas.current = setupStatus;
        // A short setup can run between two polls, so the state in the middle may never show.
        if (was !== setupStatus && !setupBusy) readTabAgain();
    }, [setupStatus, setupBusy, readTabAgain]);

    // Another live release has other values for the browser in it, and somebody else can have saved a key while a
    // change of the environment went to the server. The poll says so, and only then the page asks for them.
    const buildWas = useRef({ release: site.release_id, pending: environmentPending });
    useEffect(() => {
        const was = buildWas.current;
        buildWas.current = { release: site.release_id, pending: environmentPending };
        const arrived = was.pending && !environmentPending;
        if ((was.release !== site.release_id || arrived) && tab === 'environment')
            router.reload({ only: ['env_next_build'] });
    }, [site.release_id, environmentPending, tab]);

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
                onSuccess: () => {
                    setSetupAsked((times) => times + 1);
                    readTabAgain();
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

    const openTab = (to: SiteTab, query = '') => router.visit(siteTabHref(site.id, to) + query, siteTabVisit(to));
    // The last build on its page says how it goes.
    useLivePoll(tab === 'build' && (working || buildMoves(build)), 3000, ['build']);
    const answerView = useAnswerRange(answers_day);
    // Between deploys once a minute. A deploy can start and end between two of these, so they ask for deploys too.
    useLivePoll(
        !working && tab === 'overview',
        60_000,
        [
            'pulse',
            'uptime_days',
            'site',
            'outage',
            'database_stopped',
            'what_changed',
            'where_it_stops',
            'failed_build',
            'app_news',
            'php_limit',
            'fleet',
            'answers_day',
            ...(answerView.prop ? [answerView.prop] : []),
            'deployments',
            'latest_steps',
            'releases_kept',
            'rollback_target',
            'daemons',
        ],
        'pause',
    );
    useLivePoll(
        !working && tab === 'deployments',
        60_000,
        ['site', 'deployments', 'releases_kept', 'rollback_target', 'fleet'],
        'pause',
    );
    useLivePoll(!working && tab === 'protection', 60_000, ['site', 'protection', 'fleet'], 'pause');
    // Its server answers in its own time, and also when somebody comes from another tab.
    const asksServer = tab === 'overview' && Boolean(what_changed);
    useOnDemand(asksServer ? 'where_it_stops' : undefined, !asksServer || where_it_stops !== undefined);
    const [logSource, setLogSource] = useUrlState('source', 'web');
    /** The restart that ⌘K or the banner asks about. The buttons under Processes have their own dialogs. */
    const [restartAsk, setRestartAsk] = useState<RestartTarget | null>(null);
    const lastAsk = useRef<RestartTarget>('web');
    if (restartAsk) lastAsk.current = restartAsk;
    const canRestart = canDeploy && setupStatus === 'ok' && !environmentPending;
    const restartOf = (daemon: Daemon, className?: string) => {
        const { kind } = daemon;
        if (!canDeploy || !restartable(kind)) return null;
        return (
            <ConfirmButton
                question={`Restart the ${(daemonLabel[kind] ?? kind).toLowerCase()}?`}
                description={
                    <>
                        Sokmo restarts <code className={code}>{daemon.unit_name}</code>, so it reads the shared .env
                        again.{' '}
                        {kind === 'web'
                            ? 'Requests that arrive in the second it takes may fail.'
                            : 'A job that is running now stops and goes back on the queue.'}
                    </>
                }
                confirmLabel="Restart"
                busyLabel="Restarting"
                icon="restart"
                onConfirm={() => restart(kind)}
                busy={restarting === kind}
                disabled={environmentPending || setupStatus !== 'ok' || (restarting !== null && restarting !== kind)}
                srLabel={daemon.unit_name}
                className={className}
            >
                Restart
            </ConfirmButton>
        );
    };
    const setupAgain = (
        <Button
            variant="default"
            size="sm"
            icon="settings"
            onClick={() => runSetup()}
            loading={settingUp}
            loadingText="Starting"
            className="self-end"
        >
            Run setup again
        </Button>
    );
    const emptyDeploys = (
        <EmptyState
            art="deploys"
            title="No deployments yet"
            level="h3"
            guide={canDeploy && setupStatus === 'ok' && 'first-release'}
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
    const deploysLive = useMemo(() => deployMarks(deployments), [deployments]);
    const checks = markDeploys(pulse, deployments);
    const few = roomy ? 5 : 3;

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
    useHotkey('e', () => openTab('environment'), {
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

    // One white button on a screen: a card has the next step.
    const cardLeads =
        tab === 'protection' ||
        tab === 'backups' ||
        (tab === 'settings' && canManage && arrival !== undefined && asksToSetUp(arrival));
    const story = siteStory({
        site,
        latest,
        steps: latest_steps,
        daemons,
        failedBuild: failed_build,
        rollbackSha: rollback_target?.sha,
        canDeploy: canDeploy && !environmentPending,
        canRestart,
        toldDown: Boolean(outage) && !outage?.answers_since,
        answersAgain: Boolean(outage?.answers_since) && !outage?.unchecked,
        changed: what_changed,
        reason: where_it_stops?.reason,
        databaseStopped: database_stopped,
    });
    const lastCheck = pulse[pulse.length - 1];
    const liveDeploy = deployments.find((d) => wentLive(d) && d.release_id === site.release_id);
    const stateLabel =
        siteLook.label +
        (lastCheck && site.status === 'up' ? ` · ${lastCheck.status_code}` : '') +
        (lastCheck && site.status === 'unchecked' ? ` · last check ${shortAgo(lastCheck.checked_at)} ago` : '');
    const noRollback = !rollback_target || deploying || environmentPending || busy;
    const noDeploy = busy || environmentPending || setupBusy || !setUp;

    const appSays = what_changed && where_it_stops !== null && (
        <WhatTheAppSays stops={where_it_stops} onOpenLog={() => openTab('logs')} />
    );
    const uptime = uptime_days.length > 0 && (
        <Card as="section" aria-labelledby="uptime-title">
            <CardHeader
                id="uptime-title"
                icon="scheduler"
                title="Uptime"
                description={`${plural(uptime_days.length, 'day')} (UTC)`}
                actions={
                    (status_page || canManage) && (
                        <Link
                            href={status_page ? `/status-pages/${status_page}` : `/status-pages/create?site=${site.id}`}
                            className="text-accent-fg hover:underline"
                        >
                            {status_page ? 'Status page' : 'Create a status page'}
                        </Link>
                    )
                }
            />
            <CardBody>
                <Heatmap
                    days={uptime_days}
                    label={`Daily uptime for the last ${plural(uptime_days.length, 'day')} (UTC)`}
                />
                {outage && !outage.answers_since && incident_page && (
                    <div className="mt-3 flex justify-end">
                        <Button size="sm" variant="default" href={`/status-pages/${incident_page}?tell=${site.id}`}>
                            Tell visitors
                        </Button>
                    </div>
                )}
            </CardBody>
        </Card>
    );

    return (
        <>
            {tab === 'build' ? (
                <PageHeader
                    within
                    // Not a plain text: on a phone nothing else names the page.
                    title={<>Build</>}
                    crumbs={[{ label: 'Settings', href: siteTabHref(site.id, 'settings') }, { label: 'Build' }]}
                    backLink={{ href: siteTabHref(site.id, 'settings'), label: 'Settings' }}
                    description={<BuildSummary site={site} build={build} />}
                />
            ) : (
                <PageHeader
                    crumbs={[
                        { label: 'Sites', href: '/sites' },
                        {
                            label: site.name,
                            switcher,
                        },
                    ]}
                    title={site.name}
                    part={tab === 'php' && php ? `PHP ${php.version}` : siteTabLabel(tab)}
                    address={<SiteAddress site={site} className="text-[13px]" />}
                    pages={
                        <PartPicker
                            name={site.name}
                            tab={tab}
                            parts={siteParts(site)}
                            state={
                                tab === 'protection' && protection
                                    ? [protectionLook(protection, Date.now())]
                                    : [
                                          { tone: siteLook.tone, label: stateLabel },
                                          ...(environmentPending
                                              ? [{ tone: 'info' as const, label: 'Environment pending' }]
                                              : []),
                                      ]
                            }
                            visit={siteTabVisit}
                        />
                    }
                    menu={
                        !wide &&
                        canDeploy &&
                        !beforeFirst &&
                        deployInMenu.has(tab) && (
                            <Menu
                                size="md"
                                label={`More actions for ${site.name}`}
                                items={[
                                    {
                                        label: deploying ? 'Deploying' : 'Deploy now',
                                        icon: 'rocket',
                                        disabled: noDeploy || deploying,
                                        onSelect: () => previewDeploy(site.id),
                                    },
                                    {
                                        label: 'Roll back',
                                        icon: 'rollback',
                                        detail: rollback_target
                                            ? undefined
                                            : 'No previous healthy release is available.',
                                        disabled: noRollback,
                                        onSelect: () => setRollback(rollback_target),
                                    },
                                ]}
                            />
                        )
                    }
                    description={
                        tab === 'overview' && (
                            <div className="flex min-w-0 flex-col gap-1 pointer-coarse:gap-2">
                                <span
                                    id="site-facts"
                                    className={cn(
                                        'flex flex-wrap items-center gap-x-5 gap-y-1 font-mono text-[11.5px] text-fg-muted lg:flex-nowrap pointer-coarse:[&>span]:min-w-0 pointer-coarse:[&>span]:inline-flex pointer-coarse:[&>span]:min-h-9 pointer-coarse:[&>span]:items-center',
                                        !facts && 'max-sm:flex-nowrap max-sm:[&_[data-more]]:hidden',
                                    )}
                                >
                                    <SiteAddress
                                        site={site}
                                        className={cn(
                                            'font-sans text-[12.5px] lg:hidden',
                                            !facts && 'max-sm:[&>span]:truncate',
                                        )}
                                    />
                                    <span className="inline-flex shrink-0 items-center gap-1.5">
                                        <PartMark part="laravel" size={15} />
                                        <span className={cn(!facts && 'max-sm:sr-only')}>Laravel</span>
                                        <RuntimeChip
                                            runtime={site.runtime}
                                            runs={site.php_version}
                                            builtWith={site.built_with}
                                            className={cn('ml-1 text-[11.5px]', !facts && 'max-sm:hidden!')}
                                        />
                                        {!facts && (
                                            <span className="inline-flex sm:hidden">
                                                <RuntimeMark runtime={site.runtime} size={17} />
                                            </span>
                                        )}
                                    </span>
                                    {site.repository && (
                                        <span
                                            data-more=""
                                            title={site.repository + (site.branch ? `@${site.branch}` : '')}
                                            className="inline-flex min-w-0 items-center gap-1.5"
                                        >
                                            <GitHub size={14} className="shrink-0 text-fg-subtle" />
                                            <span className="min-w-0 [overflow-wrap:anywhere] lg:truncate">
                                                {site.repository}
                                                {site.branch ? `@${site.branch}` : ''}
                                            </span>
                                        </span>
                                    )}
                                    {site.server_name && (
                                        <span
                                            data-more=""
                                            className="inline-flex max-w-full min-w-0 items-center gap-1.5 max-lg:flex-wrap"
                                        >
                                            <Server size={14} className="shrink-0 text-fg-subtle" aria-hidden="true" />
                                            {site.server_id ? (
                                                <Link
                                                    href={`/servers/${site.server_id}`}
                                                    title={site.server_name}
                                                    className="tap-compact inline-flex min-w-0 items-center text-fg-2 pointer-coarse:-my-1.5 pointer-coarse:py-1.5 hover:text-accent-fg hover:underline"
                                                >
                                                    <span className="min-w-0 lg:truncate">{site.server_name}</span>
                                                </Link>
                                            ) : (
                                                <span className="text-fg-2">{site.server_name}</span>
                                            )}
                                            {site.server_ip && (
                                                <span data-more="" className="contents">
                                                    <Ident
                                                        kind="ip"
                                                        value={site.server_ip}
                                                        ssh
                                                        className="text-fg-muted lg:shrink-0 lg:max-xl:hidden"
                                                    />
                                                </span>
                                            )}
                                        </span>
                                    )}
                                    {Boolean(site.default_for?.length) && (
                                        <span data-more="" className="inline-flex shrink-0 font-sans">
                                            <DefaultMark />
                                        </span>
                                    )}
                                    <DetailsToggle
                                        open={facts}
                                        controls="site-facts"
                                        onToggle={() => setFacts(!facts)}
                                    />
                                </span>
                            </div>
                        )
                    }
                    // On a phone these stay at the bottom of the screen, except where they stand in the way of something else.
                    actionsClassName={
                        dirty || ownWork.has(tab) || deployInMenu.has(tab)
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
                                        title={
                                            !rollback_target ? 'No previous healthy release is available.' : undefined
                                        }
                                    >
                                        <Button
                                            variant="default"
                                            icon="rollback"
                                            disabled={noRollback}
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
                                        variant={
                                            (story?.step && tab === 'overview') || cardLeads ? 'default' : 'primary'
                                        }
                                        icon="rocket"
                                        title={withShortcut('Deploy now', 'd')}
                                        aria-keyshortcuts={ariaKeys('d')}
                                        onClick={() => previewDeploy(site.id)}
                                        loading={deploying}
                                        loadingText="Deploying"
                                        disabled={noDeploy}
                                        className="max-sm:order-last"
                                    >
                                        Deploy now
                                    </Button>
                                </>
                            )}
                        </>
                    }
                />
            )}

            {story && (
                <SiteStoryBanner
                    story={story}
                    siteId={site.id}
                    thin={tab !== 'overview'}
                    // #224, part 2: `said` takes the last line of the app's own log here, once the deploy engine keeps it.
                    onRollback={() => setRollback(rollback_target)}
                    onRestart={(target) =>
                        // Its result, and any error, show under Processes.
                        tab === 'overview'
                            ? setRestartAsk(target)
                            : router.visit(`${siteTabHref(site.id, 'overview')}?confirm=restart-${target}`)
                    }
                    onAppLog={() => (tab === 'logs' ? setLogSource('web') : openTab('logs'))}
                    onRedeploy={() => previewDeploy(site.id, undefined, latest?.release_id ?? undefined)}
                    meta={
                        outage && (
                            <>
                                <WentDown outage={outage} /> <Who outage={outage} />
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
                        canManage && (
                            <>
                                {needsSetup && (
                                    <Button
                                        size="sm"
                                        variant="default"
                                        icon="settings"
                                        onClick={() => runSetup()}
                                        loading={settingUp || setupAsked > 0}
                                        loadingText="Starting"
                                    >
                                        Run setup
                                    </Button>
                                )}
                                {canRemove && (
                                    <RemoveSite
                                        site={site}
                                        database={database_choice}
                                        databaseHost={database_host}
                                        databaseCopy={database_copy}
                                        otherCopies={database_copies}
                                        access={ssh_access}
                                        insteadSites={instead_sites}
                                    />
                                )}
                            </>
                        )
                    }
                >
                    {site.removal_error}
                    {needsSetup && (
                        <>
                            {' '}
                            {database_host?.may_be_open
                                ? 'This site may have no database until its setup runs again.'
                                : 'This site has no database until its setup runs again.'}
                            {setupError && ` ${setupError}`}
                        </>
                    )}
                </Banner>
            )}

            {site.repository_lost && (
                <Banner
                    tone="warning"
                    title={`Sokmo can no longer reach ${site.repository} on GitHub`}
                    actions={
                        canManage && (
                            <Button size="sm" variant="default" href="/github">
                                GitHub connection
                            </Button>
                        )
                    }
                >
                    The site keeps running, but new builds do not go live.{' '}
                    {canManage
                        ? 'Give the GitHub App access to this repository again.'
                        : 'Ask an owner or admin to give the GitHub App access to this repository again.'}
                </Banner>
            )}

            {php_limit && tab === 'overview' && <RanOut siteId={site.id} limit={php_limit} />}

            {app_news && tab === 'overview' && <AppNews siteId={site.id} news={app_news} canManage={canManage} />}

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
                    installation={setup_database}
                    hasDatabase={database_choice === 'local' || database_choice === 'server'}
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

            <div className="flex min-w-0 flex-col gap-3.5">
                {tab === 'deployments' ? (
                    <section aria-labelledby="deploys-title" className="flex flex-col">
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
                                    beside
                                    description={releases_kept ? `keeps ${releases_kept}` : undefined}
                                />
                                <ReleaseTrack
                                    deployments={deployments}
                                    liveRelease={site.release_id}
                                    down={site.status === 'down'}
                                />
                                <ReleaseLineage
                                    down={site.status === 'down'}
                                    deployments={deployments}
                                    liveRelease={site.release_id}
                                    repeated={site.repeated_releases}
                                    repo={site.repository}
                                />
                            </Card>
                        )}
                    </section>
                ) : tab === 'logs' ? (
                    <>
                        {app_output && (
                            <AppOutputNotice
                                key={site.id}
                                site={site}
                                output={app_output}
                                canManage={canManage}
                                locked={busy || deploying || environmentPending || setupBusy}
                            />
                        )}
                        <LogsPanel
                            key={`log-${site.id}`}
                            siteId={site.id}
                            name={site.name}
                            source={logSource}
                            streams={live_logs}
                            marks={deploysLive}
                            server={site.server_id && `/servers/${site.server_id}`}
                            onSourceChange={setLogSource}
                        />
                    </>
                ) : tab === 'environment' ? (
                    <EnvironmentPanel
                        remoteDatabase={database_choice === 'server'}
                        backedUp={database_choice === 'local' || database_choice === 'server'}
                        site={site}
                        keys={env_keys}
                        plain={env_plain}
                        nextBuild={env_next_build}
                        storage={storage_connections}
                        can_manage={can_manage}
                    />
                ) : tab === 'database' ? (
                    database_choice === 'none' ? (
                        <Card>
                            <CardHeader
                                icon="database"
                                title="No database"
                                description="This site has no managed database."
                            />
                        </Card>
                    ) : database_choice === 'file' ? (
                        <DatabaseFile baseDir={site.base_dir} />
                    ) : (
                        <DatabasePanel
                            site={site}
                            database={database}
                            disk={database_disk}
                            access={ssh_access}
                            host={database_host}
                            passwordChange={database_login_change}
                            canManage={can_manage}
                        />
                    )
                ) : tab === 'backups' && database_choice !== 'none' && site.database_kind === 'sqlite' ? (
                    <NoBackups />
                ) : tab === 'backups' ? (
                    <BackupsPanel
                        key={site.id}
                        siteId={site.id}
                        siteName={site.name}
                        domain={site.domain}
                        serverName={site.server_name}
                        hasDatabase={database_choice !== 'none'}
                        ready={setupStatus === 'ok' || Boolean(site.release_id)}
                        backups={backups}
                    />
                ) : tab === 'queue' ? (
                    <QueuePanel
                        site={site}
                        queue={queue}
                        status={queue_status}
                        canDeploy={canDeploy}
                        worker={daemons.find((daemon) => daemon.kind === 'worker')}
                        states={worker_states}
                    />
                ) : tab === 'php' ? (
                    php && (
                        <PhpPanel
                            key={site.id}
                            site={site}
                            php={php}
                            values={php_values}
                            extensions={php_extensions}
                            canManage={canManage}
                            onDirty={setDirty}
                        />
                    )
                ) : tab === 'protection' ? (
                    <ProtectionPanel key={site.id} site={site} protection={protection} canManage={canManage} />
                ) : tab === 'build' ? (
                    <BuildPanel
                        key={site.id}
                        site={site}
                        build={build}
                        canManage={canManage}
                        canDeploy={canDeploy}
                        onDirty={setDirty}
                    />
                ) : tab === 'settings' ? (
                    <FormLayout
                        // On a phone each of these stands in its own row.
                        aside={
                            roomy && (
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
                            )
                        }
                    >
                        {site.setup_waiting && (
                            <Banner
                                role="status"
                                title={
                                    environmentPending
                                        ? 'Waiting for the environment update to finish'
                                        : deploying
                                          ? 'Waiting for the deploy to finish'
                                          : 'Your changes are on their way to the server'
                                }
                            >
                                {environmentPending || deploying
                                    ? 'The saved domains and settings reach the server right after it.'
                                    : 'This takes a moment, or longer when other work on this site has to finish first.'}
                            </Banner>
                        )}
                        <SiteDomainsCard site={site} domains={domains} arrival={arrival} canManage={canManage} />
                        <SiteRunsCard site={site} canManage={canManage} />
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
                                    databaseCopy={database_copy}
                                    otherCopies={database_copies}
                                    access={ssh_access}
                                    insteadSites={instead_sites}
                                />
                            </Card>
                        )}
                    </FormLayout>
                ) : beforeFirst ? (
                    <FirstDeploy
                        site={needsSetup ? { ...site, setup_status: 'failed' } : site}
                        keys={env_keys.map(({ key }) => key)}
                        canManage={canManage}
                        canDeploy={canDeploy}
                        onEnvironment={() => openTab('environment')}
                        onDeploy={() => previewDeploy(site.id)}
                    />
                ) : (
                    <>
                        {!what_changed && (
                            <>
                                <div className="grid grid-cols-1 items-stretch gap-3.5 lg:grid-cols-[minmax(0,1fr)_auto]">
                                    <HealthStrip
                                        pulse={checks}
                                        path={site.health_path ?? '/up'}
                                        tall={uptime_days.length > 0}
                                    />
                                    {uptime}
                                </div>
                                <SiteKpis
                                    pulse={pulse}
                                    latest={latest}
                                    liveDeploy={liveDeploy}
                                    sha={site.release_sha}
                                    unknown={site.release_unknown}
                                />
                            </>
                        )}

                        {what_changed && where_it_stops !== null && (
                            <WhereItStopsCard
                                stops={where_it_stops}
                                site={site}
                                hasDatabase={database_choice === 'local' || database_choice === 'server'}
                                checkedAt={pulse.at(-1)?.checked_at}
                            />
                        )}

                        <div className="grid grid-cols-1 items-start gap-3.5 xl:grid-cols-[minmax(0,1fr)_400px]">
                            <div className="flex min-w-0 flex-col gap-3.5">
                                {what_changed && (
                                    <WhatChangedCard
                                        changed={what_changed}
                                        siteId={site.id}
                                        pulse={pulse}
                                        day={answers_day}
                                    />
                                )}
                                {!twoColumns && appSays}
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
                                        {roomy ? (
                                            <StepTimeline steps={latest_steps} deploymentId={latest.id} />
                                        ) : (
                                            <ShortSteps steps={latest_steps} deploymentId={latest.id} />
                                        )}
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
                                                    deployments.length > few ? (
                                                        <Link
                                                            href={siteTabHref(site.id, 'deployments')}
                                                            {...siteTabVisit('deployments')}
                                                            className="rounded-sm text-accent-fg hover:underline max-sm:-my-2.5"
                                                        >
                                                            All {plural(deployments.length, 'deploy')}
                                                        </Link>
                                                    ) : undefined
                                                }
                                            />
                                            <ReleaseTrack
                                                deployments={deployments}
                                                liveRelease={site.release_id}
                                                down={site.status === 'down'}
                                            />
                                            <ReleaseLineage
                                                down={site.status === 'down'}
                                                deployments={deployments.slice(0, few)}
                                                liveRelease={site.release_id}
                                                repeated={site.repeated_releases}
                                                repo={site.repository}
                                            />
                                        </Card>
                                    )}
                                </section>
                            </div>

                            <div
                                className={cn(
                                    'grid min-w-0 grid-cols-1 gap-3.5',
                                    // Too narrow for a column of their own: the two small cards stand side by side.
                                    what_changed &&
                                        uptime &&
                                        'md:max-xl:grid-cols-[auto_minmax(0,1fr)] md:max-xl:[&>:nth-child(n+3)]:col-span-full',
                                )}
                            >
                                {twoColumns && appSays}
                                {what_changed && uptime}
                                <Card as="section" aria-labelledby="daemons-title" className="flex flex-col">
                                    <CardHeader
                                        id="daemons-title"
                                        title="Processes"
                                        icon="worker"
                                        beside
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
                                    ) : !roomy ? (
                                        <ul className="divide-y divide-line-muted">
                                            {daemons.map((daemon) => (
                                                <li key={daemon.unit_name}>
                                                    <ProcessRow
                                                        daemon={daemon}
                                                        site={site}
                                                        queue={queue}
                                                        restart={restartOf(daemon)}
                                                        onOpenLog={() => openTab('logs', '?source=scheduler')}
                                                    />
                                                </li>
                                            ))}
                                        </ul>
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
                                                                    {daemon.kind === 'web' && site.port
                                                                        ? ` on port ${site.port}`
                                                                        : ''}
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
                                                            <WorkerDetail daemon={daemon} site={site} queue={queue} />
                                                        </div>
                                                    )}
                                                    {daemon.kind === 'scheduler' &&
                                                        (daemon.checked_at || daemon.stopped_at) && (
                                                            <div className="col-span-2">
                                                                <SchedulerDetail
                                                                    daemon={daemon}
                                                                    onOpenLog={() =>
                                                                        openTab('logs', '?source=scheduler')
                                                                    }
                                                                />
                                                            </div>
                                                        )}
                                                    {restartOf(
                                                        daemon,
                                                        'col-start-2 row-start-1 h-[26px] px-2 text-[12px] pointer-coarse:h-9',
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
                                    {setupStatus === 'ok' && canManage && !roomy && (
                                        <div className="border-t border-line-muted">
                                            <SettingRow
                                                name="Run setup again"
                                                about="Reapply the current service units and web server configuration."
                                            >
                                                <FormAlert messages={[setupError, pageErrors?.setup]} />
                                                {setupAgain}
                                            </SettingRow>
                                        </div>
                                    )}
                                    {setupStatus === 'ok' && canManage && roomy && (
                                        <div className="flex flex-col gap-2 border-t border-line-muted px-4 py-3">
                                            <p className="text-xs leading-normal text-fg-muted">
                                                Reapply the current service units and web server configuration.
                                            </p>
                                            <FormAlert messages={[setupError, pageErrors?.setup]} />
                                            {setupAgain}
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
                        loadingText="Restarting"
                        onClick={() => restart(lastAsk.current)}
                    >
                        Restart
                    </Button>
                </ActionBar>
            </Dialog>

            <RollbackDialog
                site={site}
                target={rollback}
                live={liveDeploy}
                busy={busy}
                close={() => setRollback(null)}
                restore={restore}
            />
        </>
    );
}

/** The address of a site, opened in a new tab. */
function SiteAddress({ site, className }: { site: SiteDetail; className?: string }) {
    return (
        <a
            href={`https://${site.domain}`}
            target="_blank"
            rel="noopener noreferrer"
            title={`Open ${site.domain} in a new tab`}
            className={cn(
                'tap-compact inline-flex max-w-full min-w-0 items-center gap-2 text-fg-muted underline-offset-4 hover:text-fg hover:underline pointer-coarse:min-h-7 pointer-coarse:py-1.5',
                className,
            )}
        >
            {site.favicon_url && <SiteMark site={site} size={16} />}
            <span className="min-w-0 max-lg:[overflow-wrap:anywhere] lg:-my-1 lg:truncate lg:py-1">{site.domain}</span>
            <ExternalLink size={14} aria-hidden="true" className="shrink-0" />
            <span className="sr-only"> (opens in a new tab)</span>
        </a>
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
    down,
    repeated,
}: {
    deployments: SiteShowPageProps['deployments'];
    liveRelease?: number | null;
    /** The site is down. */
    down: boolean;
    repeated?: number[];
    repo?: string | null;
}) {
    const liveId = servingDeploy(deployments, liveRelease)?.id;
    const looks = deployments.map((deployment) => releaseLook(deployment, deployment.id === liveId, down));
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
                                // On a phone: what it is and when, then how it went. The rest is on its page.
                                'max-sm:gap-x-2 max-sm:gap-y-1',
                                columnsFrom['36rem'],
                                'last:rounded-b-inner',
                                state === 'live' && 'bg-subtle shadow-[inset_2px_0_0_var(--color-accent-fg)]',
                            )}
                        >
                            <Cell
                                head
                                title={deployment.sha}
                                className="font-mono text-[12px] font-medium text-fg max-sm:col-start-2 max-sm:row-start-2 max-sm:flex max-sm:gap-2 max-sm:font-normal max-sm:text-fg-muted"
                            >
                                {shortSha(deployment.sha)}
                                {deployment.release_id && repeated?.includes(deployment.release_id) && (
                                    <small className="block text-fg-muted">#{deployment.release_id}</small>
                                )}
                            </Cell>
                            <Cell className="flex flex-col items-start gap-0.5 max-sm:col-start-1 max-sm:row-start-2 max-sm:flex-row max-sm:items-center">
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
                            <Cell className="@max-[36rem]:col-span-full @max-[36rem]:row-start-2 max-sm:col-span-2! max-sm:row-start-1!">
                                <Link
                                    href={`/deployments/${deployment.id}`}
                                    className={cn(
                                        'stretch-link block text-[12.5px] [overflow-wrap:anywhere] @min-[36rem]:line-clamp-2 max-sm:truncate max-sm:text-[13px] max-sm:leading-5',
                                        state === 'rolled-back' ? 'text-fg-muted line-through' : 'text-fg',
                                    )}
                                    title={deployment.message}
                                >
                                    {firstLine(deployment.message) || 'Commit message unavailable'}
                                </Link>
                                <small className="block font-mono text-[11px] text-fg-subtle max-sm:hidden">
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
/** Whether a field, or one item of its list (`queues.3`), came back with an error. */
const hasErrorFor = (errors: Record<string, string | undefined>, field: string) =>
    Object.keys(errors).some((key) => errors[key] && (key === field || key.startsWith(`${field}.`)));

type Settings = WorkerSettingsValue & { name: string; project_id?: PublicId; port: number | '' };

const settingsOf = (site: SiteDetail): Settings => ({
    name: site.name,
    project_id: site.project_id,
    port: site.port ?? '',
    workers: site.workers ?? 1,
    queues: site.queues ?? [],
});

/** The settings whose values are not the saved ones. */
const changesIn = (data: Settings, saved: Settings) =>
    Object.fromEntries(
        Object.entries(data).filter(
            ([key, value]) => JSON.stringify(value) !== JSON.stringify(saved[key as keyof Settings]),
        ),
    ) as Partial<Settings>;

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
    const { projects = [] } = usePage().props;
    const saved = settingsOf(site);
    const form = useForm<Settings>(saved);
    const changes = changesIn(form.data, saved);
    const changedCount = Object.keys(changes).length;
    const dirty = changedCount > 0;
    // Somebody else can save too: fields that nobody touched here follow the page.
    const [followed, setFollowed] = useState(saved);
    useLayoutEffect(() => {
        if (Object.keys(changesIn(saved, followed)).length === 0) return;
        setFollowed(saved);
        form.setData({ ...saved, ...changesIn(form.data, followed) });
    });
    useLayoutEffect(() => {
        onDirty(dirty || form.processing);
        return () => onDirty(false);
    }, [dirty, form.processing, onDirty]);
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const errors = form.errors as Record<string, string | undefined>;
    const rows = !useRoomy() && canManage;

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

    /** What the row of a setting says on a phone. */
    const row = (key: keyof Settings) => ({
        done: true,
        bad: hasErrorFor(errors, key),
        note: hasErrorFor(errors, key) ? 'Needs a change' : key in changes ? 'Not saved yet' : undefined,
    });

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        form.transform(() => changes);
        form.put(`/sites/${site.id}`, {
            preserveScroll: true,
            // The server may write a value in another way, such as a name.
            onSuccess: ({ props }) => form.setData(settingsOf((props as unknown as SiteShowPageProps).site)),
            onError: focusError,
        });
    }

    const nameField = (
        <SiteNameField
            value={form.data.name}
            hint={
                <>
                    <span className="block font-mono text-fg-2 [overflow-wrap:anywhere]">
                        Folder {site.base_dir} · units {site.slug}-*
                    </span>
                    Renaming keeps this folder and these units. Use 2–40 lowercase letters, digits or single hyphens.
                    Start with a letter and end with a letter or digit.
                </>
            }
            error={form.errors.name}
            onChange={(value) => {
                form.clearErrors('name');
                form.setData('name', value);
            }}
        />
    );
    const projectField = (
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
    );
    const portField = (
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
    );
    const workerFields = (only?: keyof WorkerSettingsValue) => (
        <WorkerFields
            only={only}
            value={form.data}
            onChange={change}
            errors={errors}
            disabled={form.processing || !canManage}
            workerUnit={workerUnit}
        />
    );

    return (
        <Card as="section" aria-labelledby="site-settings-title">
            <CardHeader
                id="site-settings-title"
                title="Site settings"
                icon="settings"
                description={rows ? undefined : `Name, ${site.port ? 'port, ' : ''}queue workers and their queues.`}
            />
            <form ref={formRef} onSubmit={submit} noValidate className="flex flex-col">
                <fieldset
                    disabled={!canManage}
                    className={cn('flex min-w-0 flex-col', rows ? 'divide-y divide-line-muted' : 'gap-6 px-4 pb-4')}
                >
                    <legend className="sr-only">Site settings</legend>
                    {rows && (
                        <>
                            {Object.values(errors).some(Boolean) && (
                                <div className="p-4">
                                    <FormAlert messages={Object.values(errors)} />
                                </div>
                            )}
                            <SettingRow name="Name" title="Change the name" value={form.data.name} {...row('name')}>
                                {nameField}
                            </SettingRow>
                            {projects.length > 1 && (
                                <SettingRow
                                    name="Project"
                                    title="Change the project"
                                    value={projects.find((project) => project.id === form.data.project_id)?.name}
                                    {...row('project_id')}
                                >
                                    {projectField}
                                </SettingRow>
                            )}
                            {site.port !== undefined && (
                                <SettingRow
                                    name="Port"
                                    title="Change the port"
                                    about="A new port updates the server right away."
                                    value={form.data.port}
                                    {...row('port')}
                                >
                                    {portField}
                                </SettingRow>
                            )}
                            <SettingRow
                                name="Queue workers"
                                title="Change the workers"
                                about="A new number of workers updates the server right away."
                                value={form.data.workers}
                                {...row('workers')}
                            >
                                {workerFields('workers')}
                            </SettingRow>
                            <SettingRow
                                name="Queues"
                                title="Change the queues"
                                value={form.data.queues.join(', ') || 'default'}
                                {...row('queues')}
                            >
                                {workerFields('queues')}
                            </SettingRow>
                        </>
                    )}
                    {!rows && (
                        <>
                            {nameField}
                            {projects.length > 1 && projectField}
                            {site.port !== undefined && portField}
                            {workerFields()}
                            <FormAlert messages={[errors.domain]} />
                        </>
                    )}
                </fieldset>
                {canManage ? (
                    dirty || form.processing ? (
                        <ActionBar
                            sticky
                            cancel={() => {
                                form.setData(saved);
                                form.clearErrors();
                            }}
                            busy={form.processing}
                        >
                            <Button type="submit" loading={form.processing} loadingText="Saving">
                                Save {plural(changedCount, 'change')}
                            </Button>
                        </ActionBar>
                    ) : (
                        <p className="border-t border-line-muted px-4 py-3 text-meta text-fg-muted max-sm:hidden">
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
    /** The database program that the site waits for, or that could not be installed. */
    installation?: SiteShowPageProps['setup_database'];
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

/** Where the site's units, web server file, timer and database are, until they are all on the server. */
function SetupBanner({
    hasDatabase,
    php,
    output,
    installation,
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
    const program = installation && `${partName(installation.kind)} ${installation.version}`;
    const installing = installation?.state === 'installing';
    const stages = [
        ...(program ? [['program', `Install ${program} on ${installation.server_name}`]] : []),
        ['connect', 'Connect to the server'],
        ...(php ? [['php', `Install PHP ${php}`]] : []),
        ['account', 'Prepare the site account'],
        ...(hasDatabase ? [['database', 'Prepare the database']] : []),
        ['files', 'Configure site files and services'],
        ['environment', 'Sync environment variables'],
    ];
    // The setup itself has not begun while its database program is not there.
    const active = program ? 0 : stages.findIndex(([key]) => key === stage);
    const items: ChecklistItem[] =
        active < 0 && status !== 'pending'
            ? [{ key: 'setup', label: 'Set up the site', state: status }]
            : stages.map(([key, label], i) => ({
                  key,
                  label,
                  state:
                      i < active
                          ? 'ok'
                          : i === active
                            ? installing
                                ? 'running'
                                : status
                            : failed
                              ? 'skipped'
                              : 'pending',
              }));
    const hostKey = failed && isHostKeyMismatch(error);
    const keyOf = hostKeyServer(error, { id: serverId, name: serverName }, databaseHost);
    const on = serverName ? ` on ${serverName}` : '';
    const server = serverName ?? 'the server';
    const waiting = installing
        ? {
              title: `Installing ${program} first`,
              text: 'Then the setup of this site goes on by itself. You can close this page.',
          }
        : serverStatus === 'ready' || serverStatus === undefined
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
                <h2 id="site-setup-title" className="text-answer">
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
                        Open the server
                    </Button>
                )}
                {(status !== 'pending' || installing) && <StepChecklist className="-mx-4" items={items} />}
                {installation && installation.log.length > 0 && (
                    <OutputLines lines={installation.log} live={installing} open />
                )}
                {installing && installation.error && <p className="text-ui text-fg-muted">{installation.error}</p>}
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
                {status !== 'running' && databaseHost?.may_be_open && (
                    <p className="text-ui">
                        The database on {databaseHost.name} may still be open to this site. Retry the setup, or remove
                        the site to close it.
                    </p>
                )}
                {hostKey && (
                    <p className="text-sm font-medium">
                        Sokmo didn’t connect because {keyOf.name ?? 'the server'} showed a different SSH host key than
                        the one Sokmo trusted. Check the key on the server page before you retry.
                    </p>
                )}
                {failed && (
                    <div className="flex flex-col items-start gap-3 pt-1">
                        <FormAlert title="Couldn’t retry" messages={[actionError]} className="bg-panel" />
                        <div className="flex w-full flex-wrap justify-end gap-2">
                            {canManage && databaseHost?.restart_required ? (
                                <RestartDatabaseButton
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
                                    loadingText="Retrying"
                                >
                                    Retry setup
                                </Button>
                            ) : (
                                <p className="text-xs text-fg-muted">An owner or admin can retry the setup.</p>
                            )}
                            {hostKey && keyOf.id && (
                                <Button href={`/servers/${keyOf.id}#host-key`} icon="firewall">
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
    const roomy = useRoomy();

    const good = checks.filter(ok).length;
    const p50 = pct(times, 0.5);
    const p95 = pct(times, 0.95);
    return (
        <Card as="section" aria-labelledby="pulse-title">
            <CardHeader
                id="pulse-title"
                icon="health"
                title="Health"
                beside
                description={
                    <>
                        last {checks.length > 0 ? plural(checks.length, 'check') : 'checks'} of{' '}
                        <code className="font-mono">{path}</code>
                    </>
                }
                actions={
                    <span className="num flex w-full flex-wrap items-center gap-x-4 gap-y-1 text-[12px] text-fg-muted sm:w-auto">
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
                }
            />
            <CardBody>
                {checks.length === 0 ? (
                    <p className="rounded-md border border-dashed border-line-strong/70 px-3 py-3 text-[12px] text-fg-subtle max-sm:border-0 max-sm:p-0">
                        No checks yet. Sokmo asks {path} every minute once the site serves a release.
                    </p>
                ) : (
                    <Bars
                        height={tall && roomy ? 82 : 44}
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
            </CardBody>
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
