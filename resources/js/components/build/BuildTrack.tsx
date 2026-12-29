import { withCommits } from '@/components/Commit';
import { Link } from '@inertiajs/react';
import type { CSSProperties } from 'react';

import { Card, CardHeader } from '@/components/Card';
import { StepIcon } from '@/components/Steps';
import { useNow } from '@/hooks/useNow';
import {
    buildEnded,
    elapsed,
    stationNote,
    stations,
    switched,
    timeLeft,
    trackSentence,
    type StationState,
} from '@/lib/buildTrack';
import { cn } from '@/lib/cn';
import { shortSha } from '@/lib/format';
import type { DeploymentBuild, DeploymentDetail, DeploymentStep, SiteDetail } from '@/types/models';

import { PackagesUsed } from './PackagesUsed';

const said: Record<StationState, string> = {
    pending: 'not started',
    running: 'running',
    ok: 'done',
    failed: 'failed',
    stopped: 'stopped',
};
const icon = { pending: 'pending', running: 'running', ok: 'ok', failed: 'failed', stopped: 'skipped' } as const;
const noteTone: Record<StationState, string> = {
    pending: 'text-fg-muted',
    running: 'text-info-fg',
    ok: 'text-fg-muted',
    failed: 'text-danger-fg',
    stopped: 'text-fg-2',
};

/** The live release above and the new one beside it, until it takes its place in one step. */
export function BuildTrack({
    build,
    deployment,
    site,
    steps,
    live,
    newest,
    onSelect,
    hasLog,
}: {
    build: DeploymentBuild;
    deployment: DeploymentDetail;
    site: SiteDetail;
    /** In order. */
    steps: DeploymentStep[];
    /** It is still on its way. */
    live: boolean;
    newest: boolean;
    onSelect: (position: number) => void;
    hasLog: (position: number) => boolean;
}) {
    const now = useNow(1000, live);
    const list = stations(steps, live, build.state === 'stopped');
    const at = list.findIndex(({ state }) => state === 'running' || state === 'failed' || state === 'stopped');
    const reached = at >= 0 ? at : list.findLastIndex(({ state }) => state === 'ok');
    const isLive = switched(steps);
    const label = (sha: string, id?: number | null) =>
        shortSha(sha) + (id && site.repeated_releases?.includes(id) ? ` #${id}` : '');
    // An old deploy says what was live then.
    const served = isLive
        ? label(deployment.sha)
        : newest || live
          ? site.release_sha && label(site.release_sha, site.release_id)
          : deployment.previous_sha && label(deployment.previous_sha, deployment.previous_release_id);
    const nothing = (newest || live) && !isLive && !site.release_sha;
    const other = live && build.state === 'waiting' ? build.waits_for : null;
    const sentence = trackSentence({ build, site, steps, live });
    return (
        <Card as="section" aria-labelledby="steps-title">
            <CardHeader
                id="steps-title"
                title={live ? 'On its way' : 'What happened'}
                icon="rocket"
                description={live && build.state !== 'waiting' && timeLeft(steps, now)}
                beside
            />
            <p className="px-4 pb-2 text-[13px] leading-5 text-pretty [overflow-wrap:anywhere] text-fg-2">
                {other?.site_id ? (
                    <>
                        Waits for{' '}
                        <Link
                            href={`/sites/${other.site_id}`}
                            className="tap-compact inline! py-2 font-medium text-accent-fg hover:underline"
                        >
                            {other.name}
                        </Link>
                        {sentence.slice(`Waits for ${other.name}`.length)}
                    </>
                ) : (
                    withCommits(sentence, site.repository, site.release_sha)
                )}
            </p>
            <div className="track-box">
                <div
                    className="track"
                    data-ended={live ? undefined : ''}
                    data-now={nothing ? 'nothing' : newest && site.status === 'down' && !isLive ? 'down' : undefined}
                    style={{ '--n': list.length, '--e': Math.max(0, reached) } as CSSProperties}
                >
                    <p className="track-side">
                        <span className="text-[12.5px] leading-[17px] text-fg-muted">
                            {live || newest ? 'Visitors get' : 'Visitors got'}
                        </span>
                        <Release sha={served || (nothing ? 'nothing yet' : 'the one before')} plain={!served} />
                    </p>
                    <p className="track-side track-new">
                        <span className="text-[12.5px] leading-[17px] text-fg-muted">
                            {isLive ? 'Its steps' : 'Beside it'}
                        </span>
                        {!isLive && <Release sha={label(deployment.sha)} />}
                    </p>
                    <i aria-hidden="true" className="track-live" />
                    {live && <i aria-hidden="true" className="track-ahead" data-came={isLive ? '' : undefined} />}
                    <i
                        aria-hidden="true"
                        className="track-came"
                        style={isLive && live ? { display: 'none' } : undefined}
                    />
                    <ol aria-label="Steps of this deploy">
                        {list.map((station, index) => {
                            const { name, state, typical } = station;
                            const note = stationNote(station, now, live, site.health_path);
                            const spent = elapsed(station, now);
                            const step =
                                station.steps.find(({ status }) => status === 'failed' || status === 'running') ??
                                station.steps[0];
                            const opens = step !== undefined && hasLog(step.position);
                            const content = (
                                <>
                                    <span className="track-mark">
                                        <StepIcon state={icon[state]} size={16} />
                                    </span>
                                    <span className="track-text">
                                        <span
                                            className={cn(
                                                'text-[12.5px] leading-5 font-medium',
                                                state === 'pending' ? 'text-fg-muted' : 'text-fg',
                                            )}
                                        >
                                            {name}
                                            <span className="sr-only">, {said[state]}</span>
                                        </span>
                                        <span className={cn('nums text-[11.5px] leading-4', noteTone[state])}>
                                            {note}
                                            {state === 'running' && typical !== null && (
                                                <span aria-hidden="true" className="track-bar">
                                                    <i
                                                        className="motion-safe:transition-transform motion-safe:duration-1000 motion-safe:ease-linear"
                                                        style={{
                                                            transform: `scaleX(${Math.min(1, spent / Math.max(typical, 1))})`,
                                                        }}
                                                    />
                                                </span>
                                            )}
                                        </span>
                                    </span>
                                </>
                            );
                            return (
                                <li key={name} data-state={state} data-came={index <= reached ? '' : undefined}>
                                    {opens ? (
                                        <button
                                            type="button"
                                            title={`Show “${name}” in the log`}
                                            onClick={() => onSelect(step.position)}
                                            className="track-stop rounded-md hover:[&_.track-mark]:border-fg-subtle"
                                        >
                                            {content}
                                        </button>
                                    ) : (
                                        <span className="track-stop">{content}</span>
                                    )}
                                </li>
                            );
                        })}
                    </ol>
                </div>
            </div>
            <PackagesUsed packages={build.packages} />
            {buildEnded(build) && !newest && <p className="sr-only">A newer deploy came after this one.</p>}
        </Card>
    );
}

function Release({ sha, plain = false }: { sha: string; plain?: boolean }) {
    return (
        <span className={cn('text-[13px] leading-[19px] font-medium text-fg', !plain && 'nums font-mono')}>{sha}</span>
    );
}
