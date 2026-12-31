import { ReleaseMark, releaseLook } from '@/components/Release';
import { StatusMark } from '@/components/StatusLed';
import { Time } from '@/components/Time';
import { Tooltip } from '@/components/Tooltip';
import { useScrub } from '@/components/charts/Scrub';
import { cn } from '@/lib/cn';
import { firstLine } from '@/lib/commit';
import { formatDuration, formatNumber, shortSha } from '@/lib/format';
import { underWay, wentLive, type Tone } from '@/lib/status';
import type { DeploymentRow } from '@/types/models';

/** So many have room for their commit and a large mark on a phone, and so many on a wide card. */
const FEW = 5;
const SOME = 12;
const MOST = 20;

const barFill: Record<Tone, string> = {
    ok: 'bg-success-fg',
    warn: 'bg-attention-fg/55',
    bad: 'bg-danger-fg/55',
    info: 'bg-info-fg/55 motion-safe:animate-pulse',
    done: 'bg-fg-subtle/35',
    neutral: 'bg-fg-subtle/35',
};

const plates: Record<Tone, string> = {
    ok: 'bg-success-muted',
    warn: 'bg-attention-muted',
    bad: 'bg-danger-muted',
    info: 'bg-info-muted',
    done: 'bg-raised',
    neutral: 'bg-raised',
};

/** The newest deploy of the release that serves now. */
export function servingDeploy(deployments: DeploymentRow[], release?: number | null): DeploymentRow | undefined {
    return deployments.find(
        ({ status, release_id }) => (status === 'succeeded' || status === 'failed') && release === release_id,
    );
}

/** How the last deploys ended, in one sentence. None when nobody knows it of one. */
function summary(deployments: DeploymentRow[]): string {
    if (deployments.some(({ status }) => status === 'unknown')) return '';
    const ended = deployments.filter((deployment) => !underWay(deployment));
    const live = ended.filter(wentLive).length;
    const all = formatNumber(ended.length);
    if (live === ended.length && live === 2) return 'Both deploys went live.';
    if (live === ended.length) return `All of the last ${all} deploys went live.`;
    if (live === 0) return `None of the last ${all} deploys went live.`;
    return `${formatNumber(live)} of the last ${all} deploys went live.`;
}

/**
 * The last deploys as a line in time, the newest on the right: how long each took, how it ended, which release serves,
 * and the way back when the newest one was rolled back.
 */
export function ReleaseTrack({
    deployments,
    liveRelease,
    down = false,
}: {
    /** The newest first. */
    deployments: DeploymentRow[];
    liveRelease?: number | null;
    /** The site is down. */
    down?: boolean;
}) {
    const shown = deployments.slice(0, MOST).reverse();
    const serving = servingDeploy(deployments, liveRelease);
    const looks = shown.map((deployment) => releaseLook(deployment, deployment.id === serving?.id, down));
    const { hover, setHover, controls } = useScrub(shown.length, 'The last deploys', (i) => {
        const { sha, message, duration_ms } = shown[i];
        return [shortSha(sha), looks[i].word, message, duration_ms ? `took ${formatDuration(duration_ms)}` : '']
            .filter(Boolean)
            .join(', ');
    });
    if (shown.filter((deployment) => !underWay(deployment)).length < 2) return null;

    const times = shown.flatMap(({ duration_ms }) => (duration_ms ? [duration_ms] : []));
    const longest = Math.max(...times, 1);
    const average = times.reduce((sum, time) => sum + time, 0) / times.length;
    const place = (i: number) => ((i + 0.5) / shown.length) * 100;
    const at = serving ? shown.indexOf(serving) : -1;
    const last = shown.length - 1;
    // Only the newest: what an older rollback brought back is not in this list.
    const wentBack = shown[last].status === 'rolled_back' && at >= 0 && at < last;
    const few = shown.length <= FEW;
    /** What only a wide card has room for. */
    const roomy = few ? '' : shown.length <= SOME ? 'hidden @min-[44rem]:block' : 'hidden';
    const roomyMark = few ? 'grid' : shown.length <= SOME ? 'hidden @min-[44rem]:grid' : 'hidden';
    const tight = few ? 'hidden' : shown.length <= SOME ? '@min-[44rem]:hidden' : '';
    const liveInk = at >= 0 && looks[at].tone === 'bad' ? 'text-danger-fg' : 'text-success-fg';
    const about = hover === null ? null : shown[hover];

    return (
        <div className="@container px-4 pt-1 pb-3">
            <div className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-0.5 text-[12.5px]">
                <p className="text-fg-2">{summary(shown)}</p>
                {times.length > 0 && <p className="text-fg-muted">{formatDuration(average)} on average</p>}
            </div>
            <div
                {...controls}
                className={cn('relative mt-3 touch-pan-y rounded-md', wentBack ? 'pb-9' : 'pb-6')}
                onPointerMove={(event) => {
                    const { left, width } = event.currentTarget.getBoundingClientRect();
                    const index = Math.floor(((event.clientX - left) / width) * shown.length);
                    setHover(Math.max(0, Math.min(index, last)));
                }}
            >
                <div className="flex h-10 items-end pb-1.5">
                    {shown.map(({ id, duration_ms }, i) => (
                        <span key={id} className="flex h-full min-w-0 flex-1 items-end justify-center px-[3px]">
                            <i
                                className={cn(
                                    'w-full max-w-2.5 rounded-full transition-opacity duration-[120ms]',
                                    barFill[looks[i].tone],
                                    hover !== null && hover !== i && 'opacity-50',
                                )}
                                style={{ height: `${Math.max(16, ((duration_ms ?? 0) / longest) * 100)}%` }}
                            />
                        </span>
                    ))}
                </div>
                <div className="relative h-6">
                    {/* It comes from the older deploys on the left and ends at the newest. */}
                    <i
                        className="absolute left-0 top-1/2 h-0.5 -translate-y-1/2 rounded-full bg-linear-to-r from-transparent to-line-strong to-25%"
                        style={{ right: `${100 - place(last)}%` }}
                    />
                    {shown.map(({ id }, i) => {
                        const { state, tone } = looks[i];
                        return (
                            <span
                                key={id}
                                className="absolute top-1/2 -translate-1/2 rounded-full bg-panel p-0.5"
                                style={{ left: `${place(i)}%` }}
                            >
                                <span
                                    className={cn(
                                        'size-6 place-items-center rounded-full',
                                        plates[tone],
                                        i === at &&
                                            cn('ring-1', tone === 'bad' ? 'ring-danger-fg/50' : 'ring-success-fg/50'),
                                        roomyMark,
                                    )}
                                >
                                    <ReleaseMark
                                        state={state === 'live' && tone === 'bad' ? 'failed' : state}
                                        size={14}
                                    />
                                </span>
                                <StatusMark tone={tone} size={i === at ? 11 : 9} className={cn('block', tight)} />
                            </span>
                        );
                    })}
                </div>
                {wentBack && (
                    <div
                        className="absolute bottom-[22px] h-2.5 rounded-b-lg border-x-[1.5px] border-b-[1.5px] border-dashed border-attention-fg/60"
                        style={{ left: `${place(at)}%`, right: `${100 - place(last)}%` }}
                    >
                        <svg
                            viewBox="0 0 8 5"
                            width="8"
                            height="5"
                            className="absolute -top-1 -left-[4.75px] text-attention-fg"
                        >
                            <path d="M4 0 8 5H0Z" fill="currentColor" />
                        </svg>
                        <span
                            className={cn(
                                'absolute bottom-0 left-1/2 -translate-x-1/2 translate-y-1/2 bg-panel px-1.5 text-[11px] leading-4 whitespace-nowrap text-attention-fg',
                                roomy,
                            )}
                        >
                            went back
                        </span>
                    </div>
                )}
                {shown.map(({ id, sha }, i) => (
                    <span
                        key={id}
                        // Kept inside the card when the slot of a bar is narrower than its name.
                        className="absolute bottom-0 -translate-x-1/2 text-center text-[11px] leading-4 whitespace-nowrap"
                        style={{ left: `clamp(28px, ${place(i)}%, calc(100% - 28px))` }}
                    >
                        <span
                            className={cn('font-mono', i === at ? cn('font-medium', liveInk) : 'text-fg-muted', roomy)}
                        >
                            {shortSha(sha)}
                        </span>
                        {i === at && <span className={cn('font-medium', liveInk, tight)}>{looks[i].word}</span>}
                    </span>
                ))}
                {about && hover !== null && (
                    <Tooltip
                        delay={0}
                        className="pointer-events-none absolute bottom-full z-20 mb-1.5 w-max max-w-[min(100%,240px)] -translate-x-1/2 rounded-md border border-line-strong bg-overlay px-2.5 py-2 text-[11.5px] leading-snug text-fg shadow-popover"
                        style={{ left: `clamp(min(50%, 120px), ${place(hover)}%, calc(100% - min(50%, 120px)))` }}
                    >
                        <span className="flex items-center gap-1.5">
                            <StatusMark tone={looks[hover].tone} />
                            <b className="font-medium">{looks[hover].word}</b>
                            <span className="ml-auto pl-3 font-mono text-fg-muted">{shortSha(about.sha)}</span>
                        </span>
                        <span className="mt-1 line-clamp-2 block text-fg-2">{firstLine(about.message)}</span>
                        <span className="mt-1 block text-fg-muted">
                            {about.duration_ms ? `${formatDuration(about.duration_ms)} · ` : ''}
                            <Time at={about.live_at ?? about.created_at} mode="short" />
                        </span>
                    </Tooltip>
                )}
            </div>
        </div>
    );
}
