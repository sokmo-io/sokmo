import { previewDeploy } from '@/components/deploy/DeployDialog';
import { usePermissions } from '@/hooks/usePermissions';
import { router } from '@inertiajs/react';
import { Fragment, useEffect, useRef, useState } from 'react';

import { StatusPill } from '@/components/Badge';
import { Banner } from '@/components/Banner';
import { BuildStory } from '@/components/build/BuildStory';
import { BuildTrack } from '@/components/build/BuildTrack';
import { DeployWait } from '@/components/site/DeployWait';
import { visitToast } from '@/components/Toast';
import { Button } from '@/components/Button';
import { Commit } from '@/components/Commit';
import { Card, CardHeader } from '@/components/Card';
import { Roll } from '@/components/charts';
import { DeploySteps, type TouchedRelease } from '@/components/deploy/DeploySteps';
import { DeployAgain, LiveDeployMenu } from '@/components/deploy/DeployMenus';
import { Elapsed } from '@/components/deploy/Elapsed';
import { ChangesCard, LiveBanner, ReleasePath, SinceLiveCard, StepsCard } from '@/components/deploy/WentLive';
import { goToLines, LOG_LINES_EVENT, lineNumber, LogViewer, parseLineHash } from '@/components/deploy/LogViewer';
import { ExternalLink, Stop } from '@/components/icons';
import { PageHeader } from '@/components/PageHeader';
import { SiteStoryBanner } from '@/components/SiteStoryBanner';
import { Time } from '@/components/Time';
import { useLivePoll } from '@/hooks/useLivePoll';
import { buildEnded, neverLive } from '@/lib/buildTrack';
import { cn } from '@/lib/cn';
import { useNow } from '@/hooks/useNow';
import { useRoomy } from '@/hooks/useWide';
import { firstLine } from '@/lib/commit';
import { formatClock, formatDuration, plural, shortSha } from '@/lib/format';
import { changesLayout } from '@/lib/deployChanges';
import { canMove } from '@/lib/motion';
import { siteTabHref, siteTabLabel } from '@/lib/siteParts';
import { deployStory, failedLog } from '@/lib/siteStory';
import { deploymentLook, stepStatusLabel, underWay } from '@/lib/status';
import type { DeploymentDetail, DeploymentStep, LogLine, SiteDetail } from '@/types/models';

import type { DeploymentShowPageProps } from '@/types/pages';

function deployFacts(deployment: DeploymentDetail, repo?: string) {
    const from =
        deployment.trigger === 'push'
            ? deployment.actor === 'GitHub'
                ? 'from a push'
                : `by ${deployment.actor}, from a push`
            : deployment.trigger === 'mcp'
              ? `by ${deployment.actor}, an AI agent`
              : `by ${deployment.actor}`;
    return [
        <span key="commit">
            <Commit sha={deployment.full_sha ?? deployment.sha} repo={repo} />
            {deployment.branch && ` on ${deployment.branch}`}
        </span>,
        from,
        <Time key="at" at={deployment.started_at ?? deployment.created_at} mode="near" />,
        deployment.duration_ms ? `took ${formatDuration(deployment.duration_ms)}` : null,
        deployment.built_with ? `built with ${deployment.built_with}` : null,
    ].filter((part) => part !== null);
}

function parse(value: string | null | undefined): Date | null {
    if (!value) {
        return null;
    }
    const date = new Date(value);
    return Number.isNaN(date.getTime()) ? null : date;
}

/** HH:MM:SS of a log line, when it has one. */
function lineClock(line: LogLine | undefined): string | null {
    const time = line ? formatClock(line.t) : '';
    return /^\d{2}:\d{2}:\d{2}$/.test(time) ? time : null;
}

/** The line the backend writes when a step ends: "<label> done in 2.4s", "<label> failed", "<label>: skipped". */
function isTerminator(line: LogLine, step: DeploymentStep): boolean {
    return (
        line.msg.startsWith(`${step.label} done in `) ||
        line.msg === `${step.label} failed` ||
        line.msg === `${step.label}: skipped`
    );
}

/**
 * Each step's lines in the log. The backend writes a step's command, its
 * output and one closing line, in step order, so the closing lines cut the
 * log into slices. A log in any other shape gets one guess, for the failed
 * step only: the run of non-command lines around the first error.
 */
function sliceLog(steps: DeploymentStep[], log: LogLine[]): Map<number, { from: number; to: number }> {
    const slices = new Map<number, { from: number; to: number }>();
    // The backend tags each line with the step that wrote it: the plain answer.
    if (log.some((line) => line.step_key)) {
        for (const step of steps) {
            const from = log.findIndex((line) => line.step_key === step.key);
            if (step.key && from !== -1) {
                let to = from;
                for (let index = from; index < log.length; index++) {
                    if (log[index].step_key === step.key) {
                        to = index;
                    }
                }
                slices.set(step.position, { from, to });
            }
        }
        return slices;
    }
    let cursor = 0;
    let shaped = true;
    for (const step of steps) {
        if (step.status === 'pending') {
            continue;
        }
        const end = log.findIndex((line, index) => index >= cursor && isTerminator(line, step));
        if (end === -1) {
            if (step.status === 'running' && cursor < log.length) {
                slices.set(step.position, { from: cursor, to: log.length - 1 });
                continue;
            }
            shaped = false;
            break;
        }
        slices.set(step.position, { from: cursor, to: end });
        cursor = end + 1;
    }
    if (shaped) {
        return slices;
    }

    slices.clear();
    const failed = steps.find((step) => step.status === 'failed');
    const firstError = log.findIndex((line) => line.kind === 'err');
    if (!failed || firstError === -1) {
        return slices;
    }
    let from = firstError;
    while (from > 0 && !log[from - 1].msg.startsWith('$ ') && log[from - 1].kind !== 'ok') {
        from--;
    }
    const rollback = log.findIndex((line, index) => index > firstError && /roll(ing)?\s*back/i.test(line.msg));
    let to = firstError;
    for (let index = firstError; index < (rollback === -1 ? log.length : rollback); index++) {
        if (log[index].kind === 'err') {
            to = index;
        }
    }
    slices.set(failed.position, { from, to });
    return slices;
}

const onItsWay = ({ status }: DeploymentDetail, sha: TouchedRelease['sha']): TouchedRelease =>
    status === 'queued'
        ? { sha, state: 'queued', note: 'queued', tone: 'muted' }
        : { sha, state: 'moving', note: 'on its way', tone: 'info' };

/** Nobody here knows how far a deploy is while its build is unknown. */
function asKnown(deployment: DeploymentDetail, build: DeploymentShowPageProps['build']) {
    const live = underWay(deployment);
    const buildState = build?.state;
    const unknown = [deployment.status, buildState].includes('unknown');
    const shown: DeploymentDetail = unknown && live ? { ...deployment, status: 'unknown' } : deployment;
    const look =
        live && !unknown && buildState === 'waiting'
            ? { label: 'Waiting', tone: 'neutral' as const }
            : deploymentLook(shown);
    return { live, unknown, shown, look };
}

/** The releases this deploy touched, in the order the story runs. */
function releasesFor(deployment: DeploymentDetail, site: SiteDetail): TouchedRelease[] {
    const label = (commit: string, id?: number | null) => (
        <>
            <Commit sha={commit} repo={site.repository} />
            {id && site.repeated_releases?.includes(id) ? ` #${id}` : ''}
        </>
    );
    const sha = label(deployment.full_sha ?? deployment.sha, deployment.release_id);
    const previous = deployment.previous_sha ? label(deployment.previous_sha, deployment.previous_release_id) : null;
    const serving = site.release_id === deployment.release_id;
    const restored = site.release_id === deployment.previous_release_id;
    if (deployment.status === 'unknown') return [{ sha, state: 'queued', note: 'unknown', tone: 'muted' }];
    if (site.release_unknown) {
        return [
            {
                sha,
                state: deployment.status === 'succeeded' ? 'shipped' : 'failed',
                note: 'live release unknown',
                tone: 'warn',
            },
        ];
    }
    switch (deployment.status) {
        case 'rolled_back':
            if (deployment.restored_healthy === false && previous) {
                return [
                    { sha, state: 'failed', note: 'failed', tone: 'bad' },
                    { sha: previous, state: 'failed', note: 'restored but failing', tone: 'bad' },
                ];
            }
            return [
                { sha, state: 'failed', note: 'failed', tone: 'bad' },
                ...(previous && restored
                    ? [{ sha: previous, state: 'live' as const, note: 'current', tone: 'ok' as const }]
                    : []),
            ];
        case 'succeeded':
            return [
                ...(previous && deployment.previous_release_id !== deployment.release_id
                    ? [{ sha: previous, state: 'shipped' as const, note: 'replaced', tone: 'muted' as const }]
                    : []),
                serving
                    ? { sha, state: 'live', note: 'serving', tone: 'ok' }
                    : { sha, state: 'shipped', note: 'since replaced', tone: 'muted' },
            ];
        case 'failed':
            if (deployment.build_stopped) {
                return [
                    { sha, state: 'stopped', note: 'stopped', tone: 'muted' },
                    ...(previous && restored
                        ? [{ sha: previous, state: 'live' as const, note: 'current', tone: 'ok' as const }]
                        : []),
                ];
            }
            if (serving) {
                return [{ sha, state: 'live', note: 'current', tone: 'warn' }];
            }
            if (deployment.cause === 'domain') {
                return [{ sha, state: 'shipped', note: 'since replaced', tone: 'muted' }];
            }
            if (deployment.restored_healthy === false) {
                return [{ sha, state: 'failed', note: 'restored but failing', tone: 'bad' }];
            }
            if (deployment.restored_healthy === true) {
                return [{ sha, state: 'shipped', note: 'restored', tone: 'ok' }];
            }
            if (deployment.cause === 'app') {
                return [{ sha, state: 'failed', note: 'failed', tone: 'bad' }];
            }
            return [
                deployment.cause === 'server'
                    ? { sha, state: 'failed', note: 'server problem', tone: 'warn' }
                    : { sha, state: 'failed', note: 'failed', tone: 'bad' },
                ...(previous && restored
                    ? [{ sha: previous, state: 'live' as const, note: 'current', tone: 'ok' as const }]
                    : []),
            ];
        default:
            return [
                ...(previous
                    ? [{ sha: previous, state: 'live' as const, note: 'serving', tone: 'muted' as const }]
                    : []),
                onItsWay(deployment, sha),
            ];
    }
}

function showLog() {
    document
        .querySelector('#log-title')
        ?.closest('section')
        ?.scrollIntoView({ block: 'start', behavior: canMove() ? 'smooth' : 'instant' });
}

interface ReleaseNews {
    live: boolean;
    pending: boolean;
}

function useDeploymentPolls(live: boolean, changes: DeploymentShowPageProps['changes']) {
    useLivePoll(
        live,
        2000,
        [
            'deployment',
            'site',
            'steps',
            'log',
            'cause',
            'newest',
            'rollback_sha',
            'env_keys',
            'changes',
            'build',
            'warnings',
            'fleet',
        ],
        'pause',
    );
    const serving = changes?.live === true;
    const pending = serving && changes.source === 'pending';
    const release = ['changes', 'site', 'newest', 'rollback_sha'];
    // The list of commits comes a few seconds after the end.
    useLivePoll<ReleaseNews>(
        pending,
        3000,
        { prop: 'release_news', changed: (news) => !news.live || !news.pending, reload: release },
        'pause',
    );
    // Each minute brings another health check, so there is always something to load.
    useLivePoll(serving && !pending, 60_000, release, 'pause');
}

export default function DeploymentsShow({
    deployment,
    site,
    steps,
    log,
    cause,
    newest = true,
    rollback_sha,
    env_keys = [],
    changes = null,
    build = null,
    warnings = [],
    can_deploy,
}: DeploymentShowPageProps) {
    const canDeploy = can_deploy === true;
    const roomy = useRoomy();
    const { manage } = usePermissions();
    // A build that somebody stopped has nothing to explain or to repair.
    const broken = !deployment.build_stopped && (deployment.status === 'failed' || deployment.status === 'rolled_back');
    const { live, unknown, shown, look } = asKnown(deployment, build);
    const ordered = [...steps].sort((a, b) => a.position - b.position);
    const now = useNow(1000, live);
    const started = parse(deployment.started_at) ?? parse(deployment.created_at);
    const startedAt = lineClock(log[0]) ?? (started ? formatClock(started) : null);
    const slices = sliceLog(ordered, log);
    const { line, error } = broken ? failedLog(log, cause, ordered) : { line: null, error: null };
    const story = deployStory({
        deployment,
        site,
        steps: ordered,
        cause,
        line,
        newest,
        rollbackSha: rollback_sha,
        envKeys: env_keys,
        canDeploy,
        canManage: manage,
    });
    function showStep(position: number) {
        const slice = slices.get(position);
        if (slice) goToLines({ from: lineNumber(log, slice.from), to: lineNumber(log, slice.to) });
    }

    // The log is the main content of a deploy that runs or failed. One that went live says first what
    // came with it, and its log opens with a button, a step or a link to a line.
    const [logOpen, setLogOpen] = useState(
        () =>
            deployment.status !== 'succeeded' ||
            (typeof window !== 'undefined' &&
                (parseLineHash(window.location.hash) !== null ||
                    (!changes && window.matchMedia('(width >= 1024px)').matches))),
    );
    useEffect(() => {
        const open = () => setLogOpen(true);
        window.addEventListener(LOG_LINES_EVENT, open);
        window.addEventListener('hashchange', open);
        return () => {
            window.removeEventListener(LOG_LINES_EVENT, open);
            window.removeEventListener('hashchange', open);
        };
    }, []);

    const wantsLog = useRef(false);
    useEffect(() => {
        if (!logOpen || !wantsLog.current) return;
        wantsLog.current = false;
        showLog();
    }, [logOpen]);

    // One sentence for all that a poll changed: the deploy as a whole, else its steps.
    const [statusNote, setStatusNote] = useState('');
    const told = useRef({ status: deployment.status, steps: ordered });
    useEffect(() => {
        const before = told.current;
        told.current = { status: deployment.status, steps: ordered };
        if (before.status !== deployment.status) {
            setStatusNote(`The deploy is now ${look.label.toLowerCase()}.`);
            return;
        }
        const moved = ordered.filter(
            (step) => step.status !== (before.steps.find((old) => old.position === step.position)?.status ?? 'pending'),
        );
        if (moved.length > 0) {
            setStatusNote(moved.map((step) => `${step.label}: ${stepStatusLabel[step.status]}.`).join(' '));
        }
    }, [deployment.status, look.label, steps]);

    useDeploymentPolls(live, changes);

    useEffect(() => {
        const step = /^#step-(-?\d+)$/.exec(window.location.hash);
        if (step) showStep(Number(step[1]));
    }, [log]);

    const by =
        deployment.trigger === 'push'
            ? `pushed by ${deployment.actor}`
            : deployment.trigger === 'mcp'
              ? `${deployment.actor} over MCP`
              : `by ${deployment.actor}`;

    function redeploy() {
        previewDeploy(site.id, deployment.full_sha, deployment.release_id);
    }

    const meta = [
        by,
        // The list leaves the branch out on a phone.
        !roomy && site.branch ? `branch ${site.branch}` : null,
        startedAt && !live ? `started ${startedAt}` : null,
        deployment.duration_ms && !live ? `took ${formatDuration(deployment.duration_ms)}` : null,
        deployment.built_with ? `built with ${deployment.built_with}` : null,
    ].filter((part): part is string => Boolean(part));

    const logCard = (
        <Card as="section" aria-labelledby="log-title">
            <CardHeader
                id="log-title"
                title={
                    <>
                        Log
                        <span className="text-[12px] font-normal text-fg-muted">
                            {log.length === 0 ? (
                                'no output yet'
                            ) : (
                                <Roll value={log.length} text={plural(log.length, 'line')} />
                            )}
                        </span>
                    </>
                }
                icon="logs"
                // As tall as with the button that comes at the end of a deploy.
                className={cn('mb-0 min-h-12 pointer-coarse:min-h-16', !logOpen && 'border-b-0')}
                actions={
                    !live &&
                    log.length > 0 && (
                        <Button
                            variant="invisible"
                            size="sm"
                            aria-expanded={logOpen}
                            aria-controls="deploy-log"
                            onClick={() => setLogOpen((open) => !open)}
                        >
                            {logOpen ? 'Hide log' : 'Show log'}
                        </Button>
                    )
                }
            />
            <div id="deploy-log" hidden={!logOpen}>
                {logOpen && (
                    <LogViewer
                        lines={log}
                        live={live}
                        quiet
                        flush
                        errorLine={error}
                        fileName={`${site.domain}-${shortSha(deployment.sha)}.log`}
                    />
                )}
            </div>
        </Card>
    );

    // Its own server builds it, and visitors got nothing of it yet.
    const onTrack = build !== null && !site.release_unknown && (live || neverLive(deployment, ordered)) ? build : null;
    const track = unknown || ordered.some(({ status }) => status === 'unknown') ? null : onTrack;
    const noRelease = buildEnded(build);
    const [stopping, setStopping] = useState(false);
    function stop() {
        const toast = visitToast({ loading: 'Stopping the build', failed: 'The build did not stop.' });
        setStopping(true);
        router.delete(`/deployments/${deployment.id}/build`, {
            ...toast,
            preserveScroll: true,
            onFinish: () => {
                setStopping(false);
                toast.onFinish();
            },
        });
    }

    const afterLive = warnings.length > 0 && (
        <Banner
            tone="warn"
            icon="alert"
            title={warnings[0]}
            actions={
                <Button
                    size="sm"
                    variant="default"
                    icon="logs"
                    onClick={() => {
                        if (logOpen) return showLog();
                        wantsLog.current = true;
                        setLogOpen(true);
                    }}
                >
                    See the log
                </Button>
            }
        >
            {warnings.length > 1 && <span className="text-fg-2">{warnings.slice(1).join(' ')}</span>}
        </Banner>
    );

    const commit = <Commit sha={deployment.full_sha ?? deployment.sha} repo={site.repository} />;
    const title = firstLine(deployment.message) || <>Deploy {commit}</>;
    const crumbs = [
        { label: siteTabLabel('deployments'), href: siteTabHref(site.id, 'deployments') },
        { label: shortSha(deployment.sha), content: commit },
    ];

    if (deployment.status === 'succeeded' && changes) {
        const down = site.status === 'down' && !site.release_unknown;
        const wayBack = canDeploy && changes.live && rollback_sha ? `/sites/${site.id}?confirm=rollback` : null;
        const facts = deployFacts(deployment, site.repository);
        const layout = changesLayout(changes);
        const menu = (
            <LiveDeployMenu
                deployment={deployment}
                site={site}
                build={build}
                roomy={roomy}
                canDeploy={canDeploy}
                wayBack={wayBack}
                rollbackSha={rollback_sha}
                onRedeploy={redeploy}
            />
        );
        const wide = layout === 'stack' ? 'always' : 'below-xl';
        const side = (
            <>
                {changes.health && <SinceLiveCard health={changes.health} live={changes.live} wide={wide} />}
                <StepsCard
                    steps={ordered}
                    lines={log.length}
                    logOpen={logOpen}
                    onLog={() => {
                        if (logOpen) return showLog();
                        wantsLog.current = true;
                        setLogOpen(true);
                    }}
                    onSelect={showStep}
                    hasLog={(position) => slices.has(position)}
                    packages={build?.packages}
                    wide={wide}
                />
            </>
        );
        return (
            <>
                <PageHeader
                    crumbs={crumbs}
                    within={!site.removing}
                    title={
                        <span className="sm:pointer-fine:line-clamp-3" title={deployment.message}>
                            {title}
                        </span>
                    }
                    description={
                        <span className="nums block text-[11.5px] leading-4 [overflow-wrap:anywhere]">
                            {facts.map((part, index) => (
                                <Fragment key={index}>
                                    {index > 0 && ' · '}
                                    {part}
                                </Fragment>
                            ))}
                        </span>
                    }
                    // On a tablet it stands with the buttons, not beside the title.
                    menu={<span className="contents sm:max-lg:hidden">{menu}</span>}
                    actionsClassName="max-sm:hidden"
                    actions={
                        <>
                            <span className="hidden sm:max-lg:contents">{menu}</span>
                            <Button
                                variant="default"
                                href={`https://${site.domain}`}
                                external
                                newTab
                                icon={ExternalLink}
                            >
                                View site
                            </Button>
                            {wayBack && (
                                <Button variant="default" href={wayBack} icon="rollback">
                                    Roll back
                                </Button>
                            )}
                        </>
                    }
                />
                {afterLive}
                <LiveBanner
                    repo={site.repository}
                    changes={changes}
                    down={down}
                    unknown={Boolean(site.release_unknown)}
                />
                <ReleasePath repo={site.repository} deployment={deployment} changes={changes} />
                <div
                    className={cn(
                        'grid grid-cols-1 gap-3.5',
                        layout === 'column' && 'xl:grid-cols-[minmax(0,1fr)_340px]',
                    )}
                >
                    <ChangesCard repo={site.repository} changes={changes} />
                    <div
                        className={cn(
                            'grid grid-cols-1 gap-3.5',
                            changes.health && layout === 'column' && 'xl:grid-rows-[auto_1fr]',
                        )}
                    >
                        {side}
                    </div>
                </div>
                {logOpen && logCard}
            </>
        );
    }

    return (
        <>
            <PageHeader
                crumbs={crumbs}
                within={!site.removing}
                title={
                    <span className="sm:pointer-fine:line-clamp-3" title={deployment.message}>
                        {title}
                    </span>
                }
                badge={
                    <span className="inline-flex items-center gap-2.5">
                        <StatusPill tone={look.tone}>
                            {look.label}
                            {live && started && (
                                <>
                                    <span aria-hidden="true">·</span>
                                    <Elapsed since={started.getTime()} now={now} />
                                </>
                            )}
                        </StatusPill>
                        {/* On the track of a build, "Live" is a station that is not reached yet. */}
                        {live && !build && (
                            <span className="ui-live" title="This page updates every 2 seconds">
                                <i />
                                LIVE
                            </span>
                        )}
                    </span>
                }
                description={
                    <span className="flex flex-wrap items-center gap-x-2 gap-y-1 nums text-[12px]">
                        {track && commit}
                        {meta.map((part, index) => (
                            // The dot rides at the end of its item, so a wrapped line never starts with one.
                            <span
                                key={part}
                                className="nums inline-flex items-center gap-2 whitespace-nowrap max-sm:whitespace-normal max-sm:[overflow-wrap:anywhere]"
                            >
                                {part}
                                {index < meta.length - 1 && (
                                    <span aria-hidden="true" className="text-line-strong">
                                        ·
                                    </span>
                                )}
                            </span>
                        ))}
                    </span>
                }
                actions={
                    <>
                        <Button
                            href={`/sites/${site.id}`}
                            variant="default"
                            icon="site"
                            className={cn(!site.removing && 'lg:hidden')}
                        >
                            View site
                        </Button>
                        {canDeploy && live && build?.can_stop && (
                            <Button variant="default" icon={Stop} loading={stopping} onClick={stop}>
                                Stop
                            </Button>
                        )}
                        {canDeploy && !live && (
                            <DeployAgain
                                deployment={deployment}
                                build={build}
                                broken={broken}
                                noRelease={noRelease}
                                onRedeploy={redeploy}
                            />
                        )}
                    </>
                }
            />

            {shown.status === 'queued' && shown.wait && <DeployWait wait={shown.wait} server={site.server_id} />}

            {afterLive}
            {story && onTrack && (
                <BuildStory
                    build={onTrack}
                    deployment={deployment}
                    site={site}
                    steps={ordered}
                    story={story}
                    cause={cause}
                    newest={newest}
                    canDeploy={canDeploy}
                    canManage={manage}
                    onRedeploy={redeploy}
                    onLogLine={(at) => goToLines({ from: at, to: at })}
                />
            )}
            {story && !onTrack && !deployment.build_stopped && (
                <SiteStoryBanner
                    story={story}
                    site={site}
                    hashes={[deployment.full_sha, deployment.previous_sha]}
                    said={story.said}
                    onRedeploy={redeploy}
                    onLogLine={(at) => goToLines({ from: at, to: at })}
                />
            )}

            {track ? (
                <BuildTrack
                    build={track}
                    deployment={deployment}
                    site={site}
                    steps={ordered}
                    live={live}
                    newest={newest}
                    onSelect={showStep}
                    hasLog={(position) => slices.has(position)}
                />
            ) : (
                <DeploySteps
                    steps={ordered}
                    unknown={unknown}
                    releases={releasesFor(shown, site).map((release) =>
                        release.state === 'live' && site.status === 'down'
                            ? { ...release, state: 'failed', note: 'live, but down', tone: 'bad' }
                            : release,
                    )}
                    onSelect={showStep}
                    hasLog={(position) => slices.has(position)}
                    packages={build?.packages}
                />
            )}

            {logCard}

            <p role="status" className={cn('sr-only')}>
                {statusNote}
            </p>
        </>
    );
}
