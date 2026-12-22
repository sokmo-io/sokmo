import { previewDeploy } from '@/components/deploy/DeployDialog';
import { Menu } from '@/components/Menu';
import { usePermissions } from '@/hooks/usePermissions';
import { useEffect, useRef, useState } from 'react';

import { StatusPill } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Roll } from '@/components/charts';
import { DeployRail, type RailEvent, type RailRelease } from '@/components/deploy/DeployRail';
import { Elapsed } from '@/components/deploy/Elapsed';
import { goToLines, LOG_LINES_EVENT, lineNumber, LogViewer, parseLineHash } from '@/components/deploy/LogViewer';
import { StepTimeline } from '@/components/deploy/StepTimeline';
import { PageHeader } from '@/components/PageHeader';
import { useLivePoll } from '@/hooks/useLivePoll';
import { cn } from '@/lib/cn';
import { useNow } from '@/hooks/useNow';
import { formatClock, formatDuration, plural, shortSha } from '@/lib/format';
import { isHostKeyMismatch } from '@/lib/hostKey';
import { deploymentLook, stepStatusLabel } from '@/lib/status';
import type { DeploymentCause, DeploymentDetail, DeploymentStep, LogLine, SiteDetail } from '@/types/models';

import type { DeploymentShowPageProps } from '@/types/pages';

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

function clockOnDay(line: LogLine | undefined, day: Date | null): Date | null {
    const time = lineClock(line);
    if (!line || !time || parse(line.t)) {
        return null;
    }
    const [hours, minutes, seconds] = time.split(':').map(Number);
    const millis = Number((/\d{2}:\d{2}:\d{2}\.(\d{1,3})/.exec(line.t)?.[1] ?? '0').padEnd(3, '0'));
    const date = day ? new Date(day) : new Date();
    date.setHours(hours, minutes, seconds, millis);
    return date;
}

function isRollbackStep(step: DeploymentStep): boolean {
    return step.key === 'rollback' || /roll\s*back/i.test(step.label);
}

function isSwitchStep(step: DeploymentStep): boolean {
    return step.key === 'switch' || (!step.key && /switch|point current/i.test(step.label));
}

function isHealthStep(step: DeploymentStep): boolean {
    return step.key === 'health_check' || step.key === 'health' || (!step.key && /health|check \//i.test(step.label));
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

interface Timeline {
    /** When the deploy began, ms since epoch. */
    start: number | null;
    /** When a step began, ms since epoch. */
    startOf: (step: DeploymentStep) => number | null;
    /** When a step ended, as the log's HH:MM:SS. */
    endOf: (step: DeploymentStep) => string | null;
    requested: string | null;
}

/**
 * Step times from one clock. The log's own closing lines win; otherwise the
 * steps' durations are added up from the first log line (the backend stamps
 * it with the deploy's start), so the rail and the log always agree.
 */
function timeline(deployment: DeploymentDetail, steps: DeploymentStep[], log: LogLine[]): Timeline {
    const started = parse(deployment.started_at) ?? parse(deployment.created_at);
    // An ISO stamp, or a bare "17:53:24.611" read as that time on the deploy's day.
    const firstLine = parse(log[0]?.t) ?? clockOnDay(log[0], started);
    const start = started?.getTime() ?? null;
    const anchor = firstLine?.getTime() ?? start;
    const before = new Map<number, number>();
    let elapsed = 0;
    for (const step of steps) {
        before.set(step.position, elapsed);
        if (step.status !== 'pending' && step.status !== 'running') {
            elapsed += step.duration_ms ?? 0;
        }
    }
    const fromLog = (step: DeploymentStep, match: RegExp | null) => {
        const closing = [...log].reverse().find((line) => isTerminator(line, step));
        if (closing) {
            return lineClock(closing);
        }
        const guessed = match ? [...log].reverse().find((line) => match.test(line.msg)) : undefined;
        return lineClock(guessed);
    };
    return {
        start,
        startOf: (step) =>
            parse(step.started_at)?.getTime() ?? (start === null ? null : start + (before.get(step.position) ?? 0)),
        endOf: (step) => {
            const finished = parse(step.finished_at);
            if (finished) {
                return formatClock(finished);
            }
            const match = isHealthStep(step) ? /health check failed/i : isRollbackStep(step) ? /rollback done/i : null;
            const logged = fromLog(step, match);
            if (logged) {
                return logged;
            }
            if (anchor === null) {
                return null;
            }
            return formatClock(new Date(anchor + (before.get(step.position) ?? 0) + (step.duration_ms ?? 0)));
        },
        requested: lineClock(log[0]) ?? (started ? formatClock(started) : null),
    };
}

function buildEvents(
    deployment: DeploymentDetail,
    steps: DeploymentStep[],
    times: Timeline,
    live: boolean,
): RailEvent[] {
    const events: RailEvent[] = [];
    const queued = deployment.status === 'queued';
    events.push({
        key: 'requested',
        label: queued ? 'Queued' : 'Requested',
        tone: queued ? 'warn' : 'ink',
        current: queued,
        time: times.requested,
    });

    const switchAt = steps.findIndex(isSwitchStep);
    const swap = switchAt >= 0 ? steps[switchAt] : undefined;
    const prepare = switchAt > 0 ? steps.slice(0, switchAt) : [];
    const health = steps.find(isHealthStep);
    const rollback = steps.find(isRollbackStep);
    const failed = steps.find((step) => step.status === 'failed');
    const running = steps.find((step) => step.status === 'running');

    if (prepare.length > 0 && prepare.every((step) => step.status === 'ok')) {
        events.push({ key: 'built', label: 'Built', tone: 'step', time: times.endOf(prepare[prepare.length - 1]) });
    }
    if (swap?.status === 'ok') {
        events.push({ key: 'switched', label: 'Switched', tone: 'step', time: times.endOf(swap) });
    }
    if (failed) {
        events.push({
            key: 'failed',
            label: failed === health ? 'Health check failed' : `${failed.label} failed`,
            tone: 'bad',
            time: times.endOf(failed),
        });
    }
    if (health?.status === 'ok' && deployment.status === 'succeeded') {
        events.push({ key: 'live', label: 'Live', tone: 'ok', time: times.endOf(health) });
    }
    if (rollback && deployment.restored_healthy === false) {
        events.push({ key: 'rolled-back', label: 'Rolled back, still down', tone: 'bad', time: times.endOf(rollback) });
    } else if (rollback && rollback.status === 'ok' && deployment.status === 'rolled_back') {
        events.push({ key: 'rolled-back', label: 'Rolled back', tone: 'done', time: times.endOf(rollback) });
    }
    if (running) {
        events.push({ key: 'now', label: running.label, tone: 'warn', current: true });
    }
    if (live) {
        // What is still to come, hollow and without times.
        if (swap && swap.status !== 'ok' && swap !== running) {
            events.push({ key: 'next-switch', label: 'Switch', tone: 'pending' });
        }
        if (!health || (health.status !== 'ok' && health !== running)) {
            events.push({ key: 'next-health', label: 'Health check', tone: 'pending' });
        }
        events.push({ key: 'next-live', label: 'Live', tone: 'pending' });
    }
    return events;
}

/** The releases this deploy touched, in the order the story runs. */
function releasesFor(deployment: DeploymentDetail, site: SiteDetail): RailRelease[] {
    const label = (commit: string, id?: number | null) =>
        shortSha(commit) + (id && site.repeated_releases?.includes(id) ? ` #${id}` : '');
    const sha = label(deployment.sha, deployment.release_id);
    const previous = deployment.previous_sha ? label(deployment.previous_sha, deployment.previous_release_id) : null;
    const serving = site.release_id === deployment.release_id;
    const restored = site.release_id === deployment.previous_release_id;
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
            if (serving) {
                return [{ sha, state: 'live', note: 'current', tone: 'warn' }];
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
            if (deployment.cause === 'server') {
                return [{ sha, state: 'failed', note: 'server problem', tone: 'warn' }];
            }
            return [
                { sha, state: 'failed', note: 'failed', tone: 'bad' },
                ...(previous && restored
                    ? [{ sha: previous, state: 'live' as const, note: 'current', tone: 'ok' as const }]
                    : []),
            ];
        default:
            return [
                ...(previous
                    ? [{ sha: previous, state: 'live' as const, note: 'serving', tone: 'muted' as const }]
                    : []),
                {
                    sha,
                    state: deployment.status === 'queued' ? 'queued' : 'moving',
                    note: deployment.status === 'queued' ? 'queued' : 'on its way',
                    tone: 'warn',
                },
            ];
    }
}

/**
 * The environment key a cause is about, when the text names exactly one and
 * says it is missing ("ORDER_EXPORT_BUCKET isn't set"). Anything less certain
 * returns null and the page links to the environment as a whole.
 */
function missingEnvKey(cause: DeploymentCause): string | null {
    const text = `${cause.summary} ${cause.detail ?? ''}`;
    if (!/\b(isn[’']t set|is not set|not set|missing|undefined|empty|required)\b/i.test(text)) {
        return null;
    }
    const keys = new Set(text.match(/\b[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+\b/g) ?? []);
    return keys.size === 1 ? [...keys][0] : null;
}

/** The cause is that the team has no GitHub App, so the fix lives on the GitHub page. */
function mentionsGitHubApp(cause: DeploymentCause): boolean {
    return /github app/i.test(`${cause.summary} ${cause.detail ?? ''}`);
}

export default function DeploymentsShow({ deployment, site, steps, log, cause, can_deploy }: DeploymentShowPageProps) {
    const canDeploy = can_deploy === true;
    const { manage } = usePermissions();
    const broken = deployment.status === 'failed' || deployment.status === 'rolled_back';
    const live = deployment.status === 'queued' || deployment.status === 'running';
    const rolledBack = deployment.status === 'rolled_back';
    const look = deploymentLook(deployment);
    const ordered = [...steps].sort((a, b) => a.position - b.position);
    const why = broken ? cause : null;
    const outcome =
        deployment.restored_healthy === false
            ? 'Rolled back. The previous release is also failing.'
            : rolledBack
              ? deployment.restored_healthy
                  ? 'Rolled back. The previous release is healthy.'
                  : 'Rolled back.'
              : deployment.cause === 'server'
                ? 'Server problem. No rollback ran.'
                : 'Deploy failed.';
    const now = useNow(1000, live);
    const times = timeline(deployment, ordered, log);
    const slices = sliceLog(ordered, log);
    const events = buildEvents(deployment, ordered, times, live);
    function showStep(position: number) {
        const slice = slices.get(position);
        if (slice) goToLines({ from: lineNumber(log, slice.from), to: lineNumber(log, slice.to) });
    }

    // The log is the page's main content: open on wide screens. On a phone a succeeded deploy
    // keeps it folded so the steps come first; a failed one, or a link to a line, opens it.
    const [logOpen, setLogOpen] = useState(
        () =>
            deployment.status !== 'succeeded' ||
            (typeof window !== 'undefined' &&
                (parseLineHash(window.location.hash) !== null || window.matchMedia('(width >= 1024px)').matches)),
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

    useLivePoll(live, 2000, ['deployment', 'site', 'steps', 'log', 'cause', 'fleet']);

    useEffect(() => {
        const step = /^#step-(\d+)$/.exec(window.location.hash);
        if (step) showStep(Number(step[1]));
    }, [log]);

    const stepsDone = ordered.filter((step) => step.status === 'ok').length;
    const envKey = why ? missingEnvKey(why) : null;
    // The cause card adds only what the steps and log don't already say.
    const detail =
        why?.detail &&
        why.detail.trim() !== why.summary.trim() &&
        !log.some((line) => line.msg.trim() === why.detail!.trim())
            ? why.detail
            : null;
    // "Run migrations failed" only repeats the rail; the step's last line says why.
    const restatesStep = Boolean(why && ordered.some((step) => why.summary.trim() === `${step.label} failed`));
    const headline = why && restatesStep && why.detail ? why.detail : (why?.summary ?? '');
    // The log line that shows the cause: the one naming the key or carrying the cause's words, else the first error.
    const findEvidence = () => {
        if (!why) {
            return -1;
        }
        const said = why.detail?.trim();
        const exact = log.findIndex((line) =>
            envKey ? line.msg.includes(envKey) : Boolean(said) && line.msg.trim() === said,
        );
        return exact !== -1 ? exact : log.findIndex((line) => line.kind === 'err');
    };
    const evidence = findEvidence();

    const by =
        deployment.trigger === 'push'
            ? `pushed by ${deployment.actor}`
            : deployment.trigger === 'mcp'
              ? `${deployment.actor} over MCP`
              : `by ${deployment.actor}`;

    function redeploy() {
        previewDeploy(site.id, deployment.full_sha, deployment.release_id);
    }
    function viewLogs() {
        setLogOpen(true);
        requestAnimationFrame(() => document.getElementById('log-title')?.scrollIntoView());
    }

    const meta = [
        by,
        times.requested && !live ? `started ${times.requested}` : null,
        deployment.duration_ms && !live ? `took ${formatDuration(deployment.duration_ms)}` : null,
        deployment.built_with ? `built with ${deployment.built_with}` : null,
    ].filter((part): part is string => Boolean(part));

    return (
        <>
            <PageHeader
                crumbs={[
                    { label: 'Sites', href: '/sites' },
                    { label: site.name, href: `/sites/${site.id}?tab=deployments` },
                    { label: shortSha(deployment.sha) },
                ]}
                title={deployment.message}
                badge={
                    <span className="inline-flex items-center gap-2.5">
                        <StatusPill tone={look.tone}>
                            {look.label}
                            {live && times.start !== null && (
                                <>
                                    <span aria-hidden="true">·</span>
                                    <Elapsed since={times.start} now={now} />
                                </>
                            )}
                        </StatusPill>
                        {live && (
                            <span className="ui-live" title="This page updates every 2 seconds">
                                <i />
                                LIVE
                            </span>
                        )}
                    </span>
                }
                description={
                    <span className="flex flex-wrap items-center gap-x-2 gap-y-1 font-mono text-[11.5px]">
                        {meta.map((part, index) => (
                            // The dot rides at the end of its item, so a wrapped line never starts with one.
                            <span key={part} className="nums inline-flex items-center gap-2 whitespace-nowrap">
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
                        <Button href={`/sites/${site.id}`} variant="default" icon="site">
                            View site
                        </Button>
                        {canDeploy &&
                            !live &&
                            (broken ? (
                                <Menu
                                    label="More deployment actions"
                                    items={[
                                        {
                                            label: 'Deploy again',
                                            detail: `Retry ${deployment.sha}`,
                                            onSelect: redeploy,
                                        },
                                    ]}
                                />
                            ) : (
                                <Button icon="rocket" onClick={redeploy}>
                                    Deploy again
                                </Button>
                            ))}
                    </>
                }
            />

            <div className="flex flex-col gap-3.5">
                {broken && (
                    <Card
                        as="section"
                        tone="attention"
                        aria-labelledby="cause-title"
                        className="flex flex-wrap items-center gap-x-6 gap-y-3 px-5 py-3.5"
                    >
                        <div className="flex min-w-0 flex-[1_1_24rem] flex-col gap-1">
                            <h2
                                id="cause-title"
                                className="text-[13.5px] leading-snug font-semibold [overflow-wrap:anywhere]"
                            >
                                {outcome}{' '}
                                {site.release_unknown && 'The live release is unknown. Check current on the server.'}
                            </h2>
                            {deployment.findings?.map(({ message, action }) => (
                                <p key={message} className="text-ui text-fg-2">
                                    {message}. {action}
                                </p>
                            ))}
                            {why && !deployment.findings?.length && (
                                <p className="text-ui text-fg-2">
                                    {envKey ? (
                                        <>
                                            <span className="font-mono text-[14px]">{envKey}</span> isn’t set in this
                                            site’s environment.
                                        </>
                                    ) : restatesStep && why.detail ? (
                                        <span className="font-mono text-[14px] font-medium">{headline}</span>
                                    ) : (
                                        headline
                                    )}
                                </p>
                            )}
                            {(detail || evidence >= 0) && (
                                <p className="text-[12.5px] leading-relaxed text-fg-2 [overflow-wrap:anywhere]">
                                    {detail}
                                    {detail && evidence >= 0 && ' '}
                                    {evidence >= 0 && (
                                        <a
                                            href={`#L${lineNumber(log, evidence)}`}
                                            onClick={(event) => {
                                                event.preventDefault();
                                                goToLines({
                                                    from: lineNumber(log, evidence),
                                                    to: lineNumber(log, evidence),
                                                });
                                            }}
                                            className="nums whitespace-nowrap text-fg underline decoration-line-strong underline-offset-4 hover:decoration-fg"
                                        >
                                            Log line {lineNumber(log, evidence)}
                                        </a>
                                    )}
                                </p>
                            )}
                        </div>
                        <div className="ml-auto flex flex-wrap justify-end gap-2">
                            {envKey && (
                                <Button
                                    href={`/sites/${site.id}/environment?key=${encodeURIComponent(envKey)}`}
                                    variant="default"
                                >
                                    {manage ? 'Add to environment' : 'View environment'}
                                </Button>
                            )}
                            {manage && why && !envKey && mentionsGitHubApp(why) && (
                                <Button href="/github" icon="github" variant="default">
                                    Set up GitHub
                                </Button>
                            )}
                            {site.server_id && why && isHostKeyMismatch(`${why.summary} ${why.detail ?? ''}`) && (
                                <Button href={`/servers/${site.server_id}#host-key`} variant="default">
                                    Check the host key
                                </Button>
                            )}
                            {(deployment.cause === 'server' || deployment.restored_healthy === false) &&
                                site.server_id && (
                                    <Button href={`/servers/${site.server_id}`} variant="default">
                                        View server
                                    </Button>
                                )}
                            <Button icon="logs" onClick={viewLogs}>
                                View logs
                            </Button>
                        </div>
                    </Card>
                )}
                <DeployRail releases={releasesFor(deployment, site)} events={events} />
            </div>

            <Card as="section" aria-labelledby="steps-title">
                <CardHeader
                    id="steps-title"
                    title="Steps"
                    icon="logs"
                    actions={
                        ordered.length > 0 ? (
                            <span className="num text-fg-muted">
                                <Roll value={stepsDone} text={String(stepsDone)} /> of {ordered.length} done
                            </span>
                        ) : undefined
                    }
                />
                {ordered.length > 0 ? (
                    <StepTimeline steps={ordered} onSelect={showStep} hasLog={(position) => slices.has(position)} />
                ) : (
                    <p className="mx-4 mb-4 rounded-md border border-dashed border-line-strong/70 px-3 py-3 text-[12px] text-fg-subtle">
                        Waiting in the queue. The steps appear as soon as the deploy starts.
                    </p>
                )}
            </Card>

            <section aria-labelledby="log-title" className="flex min-w-0 flex-col gap-3">
                {/* As tall as with the button that comes at the end of a deploy. */}
                <div className="flex min-h-7 flex-wrap items-center justify-between gap-x-4 gap-y-1 pointer-coarse:min-h-11">
                    <h2 id="log-title" className="text-title">
                        Log
                        <span className="num ml-2 text-[12px] font-normal text-fg-muted">
                            {log.length === 0 ? (
                                'no output yet'
                            ) : (
                                <Roll value={log.length} text={plural(log.length, 'line')} />
                            )}
                        </span>
                    </h2>
                    {!live && log.length > 0 && (
                        <Button
                            variant="invisible"
                            size="sm"
                            aria-expanded={logOpen}
                            aria-controls="deploy-log"
                            onClick={() => setLogOpen((open) => !open)}
                        >
                            {logOpen ? 'Hide log' : 'Show log'}
                        </Button>
                    )}
                </div>
                <div id="deploy-log" hidden={!logOpen}>
                    {logOpen && (
                        <LogViewer
                            lines={log}
                            live={live}
                            quiet
                            fileName={`${site.domain}-${shortSha(deployment.sha)}.log`}
                        />
                    )}
                </div>
            </section>

            <p role="status" className={cn('sr-only')}>
                {statusNote}
            </p>
        </>
    );
}
