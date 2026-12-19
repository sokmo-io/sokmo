import { router } from '@inertiajs/react';
import { useEffect, useRef, useState } from 'react';

import {
    ArrowDown,
    CircleCheck,
    CircleDashed,
    CircleX,
    Lightbulb,
    LoaderCircle,
    Play,
    Undo2,
    type LucideIcon,
} from 'lucide-react';

import { Scene } from '@/components/Art';
import { StateLabel, StatusBadge } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { FormAlert } from '@/components/FormAlert';
import { PageHeader } from '@/components/PageHeader';
import { PawChecklist, type ChecklistItem } from '@/components/PawSteps';
import { useLivePoll } from '@/hooks/useLivePoll';
import { useReducedMotion } from '@/hooks/useReducedMotion';
import { cn } from '@/lib/cn';
import { clock24, formatClock, formatDuration, shortSha } from '@/lib/format';
import { isHostKeyMismatch } from '@/lib/hostKey';
import { deploymentStatus, lookFor, siteStatus, type SceneName } from '@/lib/oyen';
import type { DeploymentCause, DeploymentDetail, DeploymentStep, LogLine, SiteDetail } from '@/types/models';
import type { DeploymentShowPageProps } from '@/types/pages';

/** How a moment in the story reads: amber while moving, red when it broke, purple for a rollback. */
type PanelTone = 'warn' | 'bad' | 'ok' | 'done' | 'neutral';

interface Panel {
    title: string;
    tone: PanelTone;
    /** HH:MM:SS, taken from the log when it can be, so panels and log agree. */
    time: string | null;
    text: string;
}

const PANEL_MS = 1300;

function isRollbackStep(step: DeploymentStep): boolean {
    return step.key === 'rollback' || /roll\s*back/i.test(step.label);
}

function clock(date: Date | null): string | null {
    return date ? clock24(date) : null;
}

/** The clock time of the first log line that matches, in the shared HH:MM:SS format. */
function logTime(log: LogLine[], match: (line: LogLine) => boolean, fromEnd = false): string | null {
    const lines = fromEnd ? [...log].reverse() : log;
    for (const line of lines) {
        if (match(line)) {
            const time = formatClock(line.t);
            if (/^\d{2}:\d{2}:\d{2}$/.test(time)) {
                return time;
            }
        }
    }
    return null;
}

function parse(value: string | null | undefined): Date | null {
    if (!value) {
        return null;
    }
    const date = new Date(value);
    return Number.isNaN(date.getTime()) ? null : date;
}

/** When a step ended, from the start time and the steps' durations. */
function endOf(start: Date | null, steps: DeploymentStep[], until: DeploymentStep | undefined): Date | null {
    if (!start || !until) {
        return null;
    }
    let elapsed = 0;
    for (const step of steps) {
        elapsed += step.duration_ms ?? 0;
        if (step === until) {
            break;
        }
    }
    return new Date(start.getTime() + elapsed);
}

function firstError(log: LogLine[]): string | null {
    return log.find((line) => line.kind === 'err')?.msg ?? null;
}

function truncate(text: string, length = 110): string {
    return text.length > length ? `${text.slice(0, length - 1)}…` : text;
}

/** A step by its engine key, falling back to its label for older rows without one. */
function findStep(steps: DeploymentStep[], key: string, label: RegExp): DeploymentStep | undefined {
    return steps.find((step) => step.key === key) ?? steps.find((step) => !step.key && label.test(step.label));
}

function ran(step: DeploymentStep | undefined): boolean {
    return step?.status === 'ok';
}

function sentenceList(parts: string[]): string {
    if (parts.length <= 1) {
        return parts.join('');
    }
    return `${parts.slice(0, -1).join(', ')} and ${parts[parts.length - 1]}`;
}

function buildPanels(deployment: DeploymentDetail, site: SiteDetail, steps: DeploymentStep[], log: LogLine[]): Panel[] {
    const start = parse(deployment.started_at) ?? parse(deployment.created_at);
    const end = parse(deployment.finished_at);
    const failed = steps.find((step) => step.status === 'failed');
    const rollback = steps.find(isRollbackStep);
    const health = site.health_path ?? '/up';
    const error = firstError(log);
    const sha = shortSha(deployment.sha);
    const live = deployment.status === 'queued' || deployment.status === 'running';

    // What actually happened, from the steps, so the story never claims a step that did not run.
    const download = findStep(steps, 'download', /download/i);
    const migrate = findStep(steps, 'migrate', /migrat/i);
    const swap = findStep(steps, 'switch', /switch|point current/i);
    const switched = ran(swap);
    const migrated = ran(migrate);
    const previous = deployment.previous_sha ?? (site.release_sha ? site.release_sha : null);

    let arrival: string;
    if (live || steps.length === 0) {
        arrival = `Release ${sha} arrives. Oyen downloads it, runs the migrations and points current at it.`;
    } else {
        const done = [
            ran(download) && 'downloads it',
            migrated && 'runs the migrations',
            switched && 'points current at it',
        ].filter((part): part is string => Boolean(part));
        arrival =
            done.length > 0
                ? `Release ${sha} arrives. Oyen ${sentenceList(done)}.`
                : `Release ${sha} arrives. Oyen sets out to download it.`;
    }

    const deploying: Panel = {
        title: 'Deploying',
        tone: 'warn',
        time: logTime(log, () => true) ?? clock(start),
        text: arrival,
    };
    const uhOh: Panel = {
        title: 'Uh oh',
        tone: 'bad',
        time: logTime(log, (line) => line.kind === 'err') ?? clock(endOf(start, steps, failed)),
        text: failed
            ? `${failed.label} failed.${error ? ` The log says: “${truncate(error)}”` : ''}`
            : 'Something went wrong, so Oyen stopped before visitors saw it.',
    };
    const lastTime = logTime(log, () => true, true) ?? clock(end);

    switch (deployment.status) {
        case 'succeeded':
            return [
                deploying,
                {
                    title: 'Back to sleep',
                    tone: 'ok',
                    time: lastTime,
                    text: `${health} answered. ${site.domain} is live${deployment.duration_ms ? ` after ${formatDuration(deployment.duration_ms)}` : ''}.`,
                },
            ];
        case 'failed': {
            if (!switched) {
                // It stopped before current moved: visitors never saw this release.
                const serving = Boolean(previous);
                return [
                    deploying,
                    { ...uhOh, time: uhOh.time ?? lastTime },
                    {
                        title: 'Nothing changed',
                        tone: 'neutral',
                        time: lastTime ?? uhOh.time,
                        text: `Oyen stopped before pointing current at ${sha}, so visitors never saw it.${
                            migrated ? ' The migrations that ran stay in the database.' : ' No migrations ran.'
                        }`,
                    },
                    serving
                        ? {
                              title: `Still serving ${shortSha(previous)}`,
                              tone: 'ok',
                              time: lastTime,
                              text: `${site.status === 'up' ? `${site.domain} stays up` : 'current still points'} on ${shortSha(previous)}, the release from before. Fix the cause and deploy again.`,
                          }
                        : {
                              title: 'Not live yet',
                              tone: 'neutral',
                              time: lastTime,
                              text: `${site.domain} has no earlier release to serve. Fix the cause and deploy again.`,
                          },
                ];
            }
            return [
                deploying,
                {
                    ...uhOh,
                    time: lastTime ?? uhOh.time,
                    text: `${uhOh.text} There was no good release to go back to, so this one needs a fix and a new deploy.`,
                },
            ];
        }
        case 'rolled_back':
            return [
                deploying,
                uhOh,
                {
                    title: 'Roll back',
                    tone: 'done',
                    time:
                        logTime(log, (line) => /roll(ing)?\s*back/i.test(line.msg)) ??
                        clock(endOf(start, steps, failed)),
                    text: `Oyen points current back at ${deployment.previous_sha ? shortSha(deployment.previous_sha) : 'the last good release'} and restarts the processes. Nobody had to press anything.`,
                },
                {
                    title: 'Back to sleep',
                    tone: 'ok',
                    time: logTime(log, () => true, true) ?? clock(end ?? endOf(start, steps, rollback)),
                    text: `${health} answers again. ${site.domain} ${site.status === 'up' ? 'is up' : 'is coming back'}.`,
                },
            ];
        default:
            return [deploying];
    }
}

function stepState(step: DeploymentStep, rolledBack: boolean): ChecklistItem['state'] {
    if (rolledBack && step.status === 'ok' && isRollbackStep(step)) {
        return 'rolled-back';
    }
    return step.status;
}

function normaliseCause(cause: DeploymentShowPageProps['cause']): DeploymentCause | null {
    if (!cause) {
        return null;
    }
    return typeof cause === 'string' ? { summary: cause } : cause;
}

/**
 * The environment key a cause is about, when the text names exactly one and
 * says it is missing ("ORDER_EXPORT_BUCKET isn't set"). Anything less certain
 * returns null and the page links to the environment as a whole.
 */
function missingEnvKey(cause: DeploymentCause): string | null {
    if (cause.env_key) {
        return cause.env_key;
    }
    const text = `${cause.summary} ${cause.detail ?? ''}`;
    if (!/\b(isn[’']t set|is not set|not set|missing|undefined|empty|required)\b/i.test(text)) {
        return null;
    }
    const keys = new Set(text.match(/\b[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+\b/g) ?? []);
    return keys.size === 1 ? [...keys][0] : null;
}

/** The cause is that the team has no GitHub App, so the fix lives in Settings → GitHub. */
function mentionsGitHubApp(cause: DeploymentCause): boolean {
    return /github app/i.test(`${cause.summary} ${cause.detail ?? ''}`);
}

// The log is a dark well in both themes, so its colours are fixed: GitHub's dark-theme fg colours.
const logColour: Record<LogLine['kind'], string> = {
    info: 'text-code-fg',
    warn: 'text-[#d29922]',
    err: 'bg-[#f8514926] text-[#ff7b72]',
    ok: 'text-[#3fb950]',
};

/** The one small scene for how the deploy ended; none when it simply shipped. */
const outcomeScene: Partial<Record<string, SceneName>> = {
    queued: 'deploying',
    running: 'deploying',
    failed: 'deploy-failed',
    rolled_back: 'rolled-back',
};

export default function DeploymentsShow({ deployment, site, steps, log, cause, can_deploy }: DeploymentShowPageProps) {
    // Missing means allowed: older backends don't send it.
    const canDeploy = can_deploy !== false;
    const [redeploying, setRedeploying] = useState(false);
    const [redeployError, setRedeployError] = useState<string | null>(null);
    const live = deployment.status === 'queued' || deployment.status === 'running';
    const rolledBack = deployment.status === 'rolled_back';
    const look = lookFor(deploymentStatus, deployment.status);
    const siteLook = lookFor(siteStatus, site.status);
    const ordered = [...steps].sort((a, b) => a.position - b.position);
    const panels = buildPanels(deployment, site, ordered, log);
    const why = normaliseCause(cause);
    const firstErrorIndex = log.findIndex((line) => line.kind === 'err');

    useLivePoll(live, 2000, ['deployment', 'site', 'steps', 'log', 'cause', 'oyen']);

    const items: ChecklistItem[] = ordered.map((step) => ({
        key: step.position,
        label: step.label,
        detail: step.command ?? undefined,
        state: stepState(step, rolledBack),
        // A step that never ran has no time and nothing worth showing.
        duration_ms: step.status === 'skipped' || step.status === 'pending' ? null : step.duration_ms,
        output: step.status === 'skipped' || step.status === 'pending' ? null : step.output,
    }));
    const envKey = why ? missingEnvKey(why) : null;

    const byline = [
        deployment.trigger === 'push'
            ? `pushed by ${deployment.actor}`
            : deployment.trigger === 'mcp'
              ? `${deployment.actor} over MCP`
              : `by ${deployment.actor}`,
        panels[0]?.time ?? null,
        deployment.duration_ms ? `took ${formatDuration(deployment.duration_ms)}` : null,
    ]
        .filter(Boolean)
        .join(' · ');

    function redeploy() {
        router.post(
            `/sites/${site.id}/deploy`,
            {},
            {
                preserveScroll: true,
                onStart: () => {
                    setRedeploying(true);
                    setRedeployError(null);
                },
                onError: (errors) =>
                    setRedeployError(errors.deploy ?? errors.sha ?? 'Oyen couldn’t start a new deploy.'),
                onFinish: () => setRedeploying(false),
            },
        );
    }

    return (
        <>
            <PageHeader
                crumbs={[
                    { label: 'Sites', href: '/sites' },
                    { label: site.domain, href: `/sites/${site.id}` },
                    { label: shortSha(deployment.sha) },
                ]}
                title={deployment.message}
                badge={<StateLabel look={look} size="sm" />}
                description={
                    <span className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
                        <span className="font-mono text-[13px] text-fg">{shortSha(deployment.sha)}</span>
                        <span>{byline}</span>
                        <span className="inline-flex items-center gap-1.5">
                            <span>Site</span>
                            <StatusBadge
                                look={siteLook}
                                detail={
                                    site.release_sha && site.status === 'up'
                                        ? `on ${shortSha(site.release_sha)}`
                                        : undefined
                                }
                            />
                        </span>
                    </span>
                }
                actions={
                    <>
                        <Button href={`/sites/${site.id}`} variant="default" icon="site">
                            View site
                        </Button>
                        {canDeploy && !live && !why && (
                            <Button icon="deploy" onClick={redeploy} loading={redeploying} loadingText="Starting…">
                                Deploy again
                            </Button>
                        )}
                    </>
                }
            />

            {!why && <FormAlert messages={[redeployError]} />}

            {why && (
                <Card as="section" tone="attention" aria-labelledby="cause-title" className="flex gap-3 px-4 py-3.5">
                    <Lightbulb
                        size={16}
                        strokeWidth={2}
                        aria-hidden="true"
                        className="mt-0.5 shrink-0 text-attention-fg"
                    />
                    <div className="flex min-w-0 flex-1 flex-col gap-2">
                        <h2 id="cause-title" className="text-sm font-semibold [overflow-wrap:anywhere]">
                            Likely cause: {why.summary}
                        </h2>
                        {why.detail && (
                            <p className="text-sm leading-snug text-fg [overflow-wrap:anywhere]">{why.detail}</p>
                        )}
                        <div className="flex flex-wrap gap-2 pt-0.5">
                            {envKey && (
                                <Button
                                    href={`/sites/${site.id}/environment?key=${encodeURIComponent(envKey)}`}
                                    icon="env"
                                    variant="default"
                                    className="h-auto min-h-8 max-w-full py-1.5"
                                >
                                    <span className="[overflow-wrap:anywhere] whitespace-normal">Add {envKey}</span>
                                </Button>
                            )}
                            {!envKey && mentionsGitHubApp(why) && (
                                <Button href="/settings/github" icon="github" variant="default">
                                    Set up GitHub
                                </Button>
                            )}
                            {site.server_id && isHostKeyMismatch(`${why.summary} ${why.detail ?? ''}`) && (
                                <Button href={`/servers/${site.server_id}#host-key`} icon="firewall" variant="default">
                                    Check the host key
                                </Button>
                            )}
                            {canDeploy && (
                                <Button icon="deploy" onClick={redeploy} loading={redeploying} loadingText="Starting…">
                                    Deploy again
                                </Button>
                            )}
                        </div>
                        <FormAlert messages={[redeployError]} className="bg-canvas" />
                    </div>
                </Card>
            )}

            <Story panels={panels} live={live} scene={outcomeScene[deployment.status]} />

            <div className="grid grid-cols-1 items-start gap-6 xl:grid-cols-[minmax(0,2fr)_minmax(0,3fr)]">
                <Card as="section" aria-labelledby="steps-title">
                    <CardHeader
                        id="steps-title"
                        title="Steps"
                        actions={
                            deployment.duration_ms ? (
                                <span className="nums text-xs text-fg-muted">
                                    {formatDuration(deployment.duration_ms)}
                                </span>
                            ) : undefined
                        }
                    />
                    {items.length > 0 ? (
                        <div aria-live={live ? 'polite' : undefined}>
                            <PawChecklist items={items} />
                        </div>
                    ) : (
                        <p className="px-4 py-4 text-sm text-fg-muted">
                            Waiting in the queue. The steps appear as soon as the deploy starts.
                        </p>
                    )}
                </Card>

                <Card as="section" aria-labelledby="log-title" className="overflow-hidden">
                    <CardHeader
                        id="log-title"
                        title="Log"
                        className="rounded-t-none"
                        actions={
                            firstErrorIndex >= 0 ? (
                                <a
                                    href="#first-error"
                                    className="inline-flex min-h-7 items-center gap-1 rounded-sm text-xs font-medium text-danger-fg hover:underline"
                                >
                                    <ArrowDown size={12} aria-hidden="true" />
                                    Jump to the first error
                                </a>
                            ) : undefined
                        }
                    />
                    {log.length === 0 ? (
                        <p className="bg-code px-4 py-6 font-mono text-xs text-code-muted">No output yet.</p>
                    ) : (
                        <ol
                            tabIndex={0}
                            aria-label="Deploy log"
                            className="focus-inset max-h-[560px] overflow-auto bg-code py-2.5 font-mono text-xs leading-[1.75]"
                        >
                            {log.map((line, index) => (
                                <li
                                    key={index}
                                    id={index === firstErrorIndex ? 'first-error' : undefined}
                                    className={cn(
                                        'flex scroll-mt-4 gap-3 px-4 whitespace-pre-wrap',
                                        logColour[line.kind],
                                    )}
                                >
                                    <span className="nums w-[9ch] shrink-0 text-code-muted select-none">
                                        {formatClock(line.t)}
                                    </span>
                                    <span className="min-w-0 break-words">
                                        {line.kind === 'err' && <span className="sr-only">Error: </span>}
                                        {line.msg}
                                    </span>
                                </li>
                            ))}
                        </ol>
                    )}
                </Card>
            </div>
        </>
    );
}

const panelLook: Record<PanelTone, { icon: LucideIcon; ring: string }> = {
    warn: { icon: LoaderCircle, ring: 'border-attention-line bg-attention-muted text-attention-fg' },
    bad: { icon: CircleX, ring: 'border-danger-line bg-danger-muted text-danger-fg' },
    ok: { icon: CircleCheck, ring: 'border-success-line bg-success-muted text-success-fg' },
    done: { icon: Undo2, ring: 'border-done-line bg-done-muted text-done-fg' },
    neutral: { icon: CircleDashed, ring: 'border-line bg-subtle text-fg-muted' },
};

/**
 * The deploy told as a short timeline, newest last, with one small Oyen
 * scene for how it ended. Replay walks through the moments in turn.
 */
function Story({ panels, live, scene }: { panels: Panel[]; live: boolean; scene?: SceneName }) {
    const [active, setActive] = useState(-1);
    const timers = useRef<number[]>([]);
    const reduceMotion = useReducedMotion();

    useEffect(() => () => timers.current.forEach((timer) => window.clearTimeout(timer)), []);

    function replay() {
        timers.current.forEach((timer) => window.clearTimeout(timer));
        timers.current = panels.map((_, index) => window.setTimeout(() => setActive(index), index * PANEL_MS));
        timers.current.push(window.setTimeout(() => setActive(-1), panels.length * PANEL_MS + 600));
    }

    const caption =
        active === -1
            ? live
                ? 'Still working. This fills in as it happens.'
                : ''
            : `Step ${active + 1} of ${panels.length}: ${panels[active].title.toLowerCase()}.`;

    return (
        <Card as="section" aria-labelledby="story-title">
            <CardHeader
                id="story-title"
                title="What happened"
                actions={
                    panels.length > 1 && (
                        <Button variant="invisible" size="sm" icon={Play} onClick={replay}>
                            Replay
                        </Button>
                    )
                }
            />
            <div className="flex items-start gap-6 px-4 py-4">
                <ol className="flex min-w-0 max-w-3xl flex-1 flex-col">
                    {panels.map((panel, index) => {
                        const look = panelLook[panel.tone];
                        const PanelIcon = look.icon;
                        const dimmed = active !== -1 && active !== index;
                        const last = index === panels.length - 1 && !live;
                        return (
                            <li
                                key={panel.title}
                                className={cn(
                                    'relative flex gap-3 pb-4 transition-opacity duration-200',
                                    last && 'pb-0',
                                    dimmed && 'opacity-35',
                                )}
                            >
                                {!last && (
                                    <span
                                        aria-hidden="true"
                                        className="absolute top-7 bottom-0 left-[13px] w-px bg-line-muted"
                                    />
                                )}
                                <span
                                    className={cn(
                                        'relative grid size-7 shrink-0 place-items-center rounded-full border',
                                        look.ring,
                                    )}
                                >
                                    <PanelIcon
                                        size={14}
                                        strokeWidth={2}
                                        aria-hidden="true"
                                        className={cn(
                                            panel.tone === 'warn' &&
                                                live &&
                                                index === panels.length - 1 &&
                                                !reduceMotion &&
                                                'animate-spin [animation-duration:2s]',
                                        )}
                                    />
                                </span>
                                <div className="flex min-w-0 flex-1 flex-col gap-0.5 pt-1">
                                    <div className="flex flex-wrap items-baseline gap-x-2">
                                        <h3 className="text-sm font-semibold">{panel.title}</h3>
                                        {panel.time && (
                                            <time
                                                dateTime={panel.time}
                                                className="nums font-mono text-xs text-fg-muted"
                                            >
                                                {panel.time}
                                            </time>
                                        )}
                                    </div>
                                    <p className="text-sm leading-snug text-fg-muted [overflow-wrap:anywhere]">
                                        {panel.text}
                                    </p>
                                </div>
                            </li>
                        );
                    })}
                    {live && (
                        <li className="relative flex gap-3">
                            <span className="grid size-7 shrink-0 place-items-center rounded-full border border-dashed border-line text-fg-subtle">
                                <CircleDashed size={14} aria-hidden="true" />
                            </span>
                            <p className="min-w-0 flex-1 pt-1 text-sm leading-snug text-fg-muted">
                                Next: the health check. A good answer means it is live; a bad one means Oyen rolls it
                                back.
                            </p>
                        </li>
                    )}
                </ol>
                {scene && (
                    <Scene
                        name={scene}
                        alt=""
                        style={{ height: 96, width: 'auto' }}
                        className="ml-auto hidden shrink-0 self-center sm:block"
                    />
                )}
            </div>
            <p role="status" className={cn('px-4 pb-3 text-xs text-fg-muted', !caption && 'sr-only')}>
                {caption}
            </p>
        </Card>
    );
}
