import { formatDuration, shortSha } from '@/lib/format';
import type { DeploymentBuild, DeploymentDetail, DeploymentStep, SiteDetail } from '@/types/models';

export type StationState = 'pending' | 'running' | 'ok' | 'failed' | 'stopped';

/** What a person knows as one part of a deploy. It covers one or more steps. */
export interface Station {
    name: string;
    state: StationState;
    steps: DeploymentStep[];
    /** What its steps took so far. */
    ms: number;
    /** Since when its running step works. */
    since: number | null;
    typical: number | null;
}

const code = { name: 'Code', keys: ['build_code'] };
const live = [
    { name: 'Database', keys: ['migrate', 'before_live'] },
    { name: 'Try it', keys: ['try_release'] },
    { name: 'Live', keys: ['switch', 'restart', 'schedule_interrupt', 'health_check', 'after_live'] },
];
const usual = [
    code,
    { name: 'Packages', keys: ['build_packages'] },
    { name: 'Prepare', keys: ['build_prepare', 'build_pack', 'download', 'link_shared'] },
    ...live,
];
/** For an app with a frontend. Its part comes in the middle of what is `Prepare` for the others. */
const withFrontend = [
    code,
    { name: 'Packages', keys: ['build_packages', 'build_prepare'] },
    { name: 'Frontend', keys: ['build_node', 'build_frontend'] },
    { name: 'Prepare', keys: ['build_pack', 'download', 'link_shared'] },
    ...live,
];

const time = (value: string | null | undefined) => {
    const at = value ? Date.parse(value) : NaN;
    return Number.isNaN(at) ? null : at;
};

function stateOf(steps: DeploymentStep[], live: boolean, stopped: boolean): StationState {
    const ended = stopped ? 'stopped' : 'failed';
    if (steps.some(({ status }) => status === 'failed')) return ended;
    // A build that was cut off leaves its step as it was.
    if (steps.some(({ status }) => status === 'running')) return live ? 'running' : ended;
    if (stopped && steps.some(({ status, started_at }) => status === 'skipped' && started_at)) return ended;
    const begun = steps.some(({ status }) => status === 'ok');
    const waits = steps.some(({ status }) => status === 'pending');
    if (begun && waits) return live ? 'running' : 'pending';
    return begun || (steps.length > 0 && !waits && live) ? 'ok' : 'pending';
}

/** The steps of a deploy that its own server builds, as the stations of its track. */
export function stations(steps: DeploymentStep[], isLive: boolean, stopped = false): Station[] {
    const parts = steps.some(({ key }) => key === 'build_frontend') ? withFrontend : usual;
    const grouped = parts.map(() => [] as DeploymentStep[]);
    let at = 0;
    for (const step of steps) {
        if (step.key === 'rollback') continue;
        const known = parts.findIndex(({ keys }) => keys.includes(step.key ?? ''));
        // A step without a station of its own belongs to the one before it.
        if (known >= 0) at = known;
        grouped[at].push(step);
    }
    return parts.flatMap(({ name }, index) => {
        const own = grouped[index];
        // Without steps yet, the usual ones are to come.
        if (own.length === 0 && steps.length > 0 && name !== 'Live') return [];
        const running = own.find(({ status }) => status === 'running');
        const typical = own.map(({ typical_duration_ms }) => typical_duration_ms);
        return [
            {
                name,
                state: stateOf(own, isLive, stopped),
                steps: own,
                ms: own.reduce((sum, { duration_ms }) => sum + (duration_ms ?? 0), 0),
                since: time(running?.started_at),
                typical:
                    own.length > 0 && typical.every((ms) => ms != null)
                        ? typical.reduce<number>((a, b) => a + b!, 0)
                        : null,
            },
        ];
    });
}

export const switched = (steps: DeploymentStep[]) =>
    steps.some(({ key, status }) => key === 'switch' && status === 'ok');

/** How long a station works by now. */
export const elapsed = ({ ms, since }: Station, now: number) => ms + (since === null ? 0 : Math.max(0, now - since));

/** "about 10 s left", once every step to come is known from earlier deploys. */
export function timeLeft(steps: DeploymentStep[], now: number): string | null {
    let left = 0;
    for (const { key, status, started_at, typical_duration_ms } of steps) {
        if (key === 'rollback' || status === 'ok' || status === 'skipped') continue;
        if (typical_duration_ms == null) return null;
        const spent = status === 'running' ? Math.max(0, now - (time(started_at) ?? now)) : 0;
        left += Math.max(0, typical_duration_ms - spent);
    }
    if (steps.length === 0) return null;
    const seconds = Math.round(left / 1000);
    if (seconds < 5) return 'a few seconds left';
    if (seconds < 60) return `about ${seconds < 10 ? seconds : Math.round(seconds / 5) * 5} s left`;
    return `about ${Math.round(seconds / 60)} min left`;
}

/** The small line under a station. `reached`: the track came as far as this one. */
export function stationNote(station: Station, now: number, live: boolean, tryPath?: string): string {
    const took = elapsed(station, now);
    switch (station.state) {
        case 'ok':
            return station.steps.every(({ status }) => status === 'skipped')
                ? 'not needed'
                : took > 0
                  ? formatDuration(took)
                  : 'done';
        case 'running': {
            const seconds = `${Math.max(0, Math.floor(took / 1000))}\u00a0s`;
            return station.typical === null ? seconds : `${seconds}, usually ${formatDuration(station.typical)}`;
        }
        case 'failed':
        case 'stopped':
            return took > 0 ? `stopped after ${formatDuration(took)}` : 'stopped';
        case 'pending':
            if (!live) return 'not reached';
            if (station.name === 'Live') return 'in one step';
            return station.name === 'Try it' ? (tryPath ?? '') : '';
    }
}

/** What visitors get while the new release is made, in one sentence. */
export function trackSentence({
    build,
    site,
    steps,
    live,
}: {
    build: DeploymentBuild;
    site: SiteDetail;
    steps: DeploymentStep[];
    live: boolean;
}): string {
    if (!live) return 'Nobody has seen the new release.';
    if (build.state === 'waiting') {
        const { waits_for: other } = build;
        return other
            ? `Waits for ${other.name}, which builds on ${site.server_name ?? 'this server'} now.`
            : 'The build starts in a moment.';
    }
    if (switched(steps)) return 'Visitors get the new release now. Sokmo checks that it answers.';
    const tries = steps.some(({ key }) => key === 'try_release');
    if (!site.release_sha)
        return `Nothing is live yet. The site opens when this release ${tries ? 'answers' : 'is ready'}.`;
    if (site.status === 'down') return 'The site is down now. The new release takes its place when it is ready.';
    return `Visitors stay on ${shortSha(site.release_sha)} until the new one ${tries ? 'answers' : 'is ready'}.`;
}

/** Whether the build itself ended without a release. */
export const buildEnded = (build: DeploymentBuild | null | undefined): build is DeploymentBuild =>
    build?.state === 'failed' || build?.state === 'stopped';

/** Whether the deploy ended before visitors could get anything of it. */
export const neverLive = (deployment: DeploymentDetail, steps: DeploymentStep[]) =>
    deployment.status === 'failed' &&
    !steps.some(({ key, status }) => key === 'switch' && (status === 'ok' || status === 'failed'));
