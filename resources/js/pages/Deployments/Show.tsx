import { previewDeploy } from '@/components/deploy/DeployDialog';
import { Menu } from '@/components/Menu';
import { usePermissions } from '@/hooks/usePermissions';
import { useEffect, useRef, useState } from 'react';

import { StatusPill } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Roll } from '@/components/charts';
import { DeploySteps, type TouchedRelease } from '@/components/deploy/DeploySteps';
import { Elapsed } from '@/components/deploy/Elapsed';
import { goToLines, LOG_LINES_EVENT, lineNumber, LogViewer, parseLineHash } from '@/components/deploy/LogViewer';
import { PageHeader } from '@/components/PageHeader';
import { SiteStoryBanner } from '@/components/SiteStoryBanner';
import { useLivePoll } from '@/hooks/useLivePoll';
import { cn } from '@/lib/cn';
import { useNow } from '@/hooks/useNow';
import { useRoomy } from '@/hooks/useWide';
import { formatClock, formatDuration, plural, shortSha } from '@/lib/format';
import { siteTabHref, siteTabLabel } from '@/lib/siteParts';
import { deployStory, errorLine } from '@/lib/siteStory';
import { deploymentLook, stepStatusLabel } from '@/lib/status';
import type { DeploymentDetail, DeploymentStep, LogLine, SiteDetail } from '@/types/models';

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

/** The releases this deploy touched, in the order the story runs. */
function releasesFor(deployment: DeploymentDetail, site: SiteDetail): TouchedRelease[] {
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
                    tone: deployment.status === 'queued' ? 'muted' : 'info',
                },
            ];
    }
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
    can_deploy,
}: DeploymentShowPageProps) {
    const canDeploy = can_deploy === true;
    const roomy = useRoomy();
    const { manage } = usePermissions();
    const broken = deployment.status === 'failed' || deployment.status === 'rolled_back';
    const live = deployment.status === 'queued' || deployment.status === 'running';
    const look = deploymentLook(deployment);
    const ordered = [...steps].sort((a, b) => a.position - b.position);
    const now = useNow(1000, live);
    const started = parse(deployment.started_at) ?? parse(deployment.created_at);
    const startedAt = lineClock(log[0]) ?? (started ? formatClock(started) : null);
    const slices = sliceLog(ordered, log);
    const line = broken ? errorLine(log, cause, ordered.find((step) => step.status === 'failed')?.key) : null;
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

    // The log is the page's main content: open on wide screens. On a phone a succeeded deploy
    // keeps it folded; a failed one, or a link to a line, opens it.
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

    useLivePoll(live, 2000, [
        'deployment',
        'site',
        'steps',
        'log',
        'cause',
        'newest',
        'rollback_sha',
        'env_keys',
        'fleet',
    ]);

    useEffect(() => {
        const step = /^#step-(\d+)$/.exec(window.location.hash);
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

    return (
        <>
            <PageHeader
                crumbs={[
                    { label: siteTabLabel('deployments'), href: siteTabHref(site.id, 'deployments') },
                    { label: shortSha(deployment.sha) },
                ]}
                within={!site.removing}
                title={deployment.message}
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
                        {canDeploy &&
                            !live &&
                            (broken ? (
                                <Menu
                                    size="md"
                                    label="More deployment actions"
                                    items={[
                                        {
                                            label: 'Deploy again',
                                            icon: 'rocket',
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

            {story && (
                <SiteStoryBanner
                    story={story}
                    siteId={site.id}
                    said={story.said}
                    onRedeploy={redeploy}
                    onLogLine={(at) => goToLines({ from: at, to: at })}
                />
            )}

            <DeploySteps
                steps={ordered}
                releases={releasesFor(deployment, site).map((release) =>
                    release.state === 'live' && site.status === 'down'
                        ? { ...release, state: 'failed', note: 'live, but down', tone: 'bad' }
                        : release,
                )}
                onSelect={showStep}
                hasLog={(position) => slices.has(position)}
            />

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
                            errorLine={line}
                            fileName={`${site.domain}-${shortSha(deployment.sha)}.log`}
                        />
                    )}
                </div>
            </Card>

            <p role="status" className={cn('sr-only')}>
                {statusNote}
            </p>
        </>
    );
}
