import { cn } from '@/lib/cn';
import { deploymentLook, type IconName, type Tone } from '@/lib/status';
import type { DeploymentStatus } from '@/types/models';

import { Icon } from './Icon';
import type { IconSize } from './icons';

export type ReleaseState = 'live' | 'shipped' | 'moving' | 'failed' | 'stopped' | 'rolled-back' | 'queued';

export function releaseState(status: DeploymentStatus, live: boolean): ReleaseState {
    switch (status) {
        case 'succeeded':
            return live ? 'live' : 'shipped';
        case 'running':
            return 'moving';
        case 'queued':
        case 'unknown':
            return 'queued';
        case 'rolled_back':
            return 'rolled-back';
        default:
            return 'failed';
    }
}

/**
 * A deploy's word and tone in a list: the one that serves stands out from the ones it replaced.
 * `note` goes on a line of its own, because the column fits one word.
 */
export function releaseLook(
    deployment: { status: DeploymentStatus; restored_healthy?: boolean | null; build_stopped?: boolean },
    live: boolean,
    /** Its site is down, so the release is live but serves nobody. */
    down = false,
): { state: ReleaseState; word: string; note?: string; tone: Tone } {
    const state = deployment.build_stopped ? 'stopped' : releaseState(deployment.status, live);
    if (state === 'live' && down) return { state, word: 'Down', tone: 'bad' };
    if (state === 'live') return { state, word: 'Serving', tone: 'ok' };
    if (state === 'shipped') return { state, word: 'Shipped', tone: 'neutral' };
    const look = deploymentLook(deployment);
    if (live && state === 'failed') return { state, word: 'Failed', note: 'current', tone: look.tone };
    const [word, note] = look.label.split(' · ');
    return { state, word, note, tone: look.tone };
}

const marks: Record<ReleaseState, { icon: IconName; colour: string }> = {
    live: { icon: 'badge-up', colour: 'text-success-fg' },
    shipped: { icon: 'release', colour: 'text-fg-muted' },
    moving: { icon: 'badge-deploying', colour: 'text-info-fg motion-safe:animate-spin-slow' },
    queued: { icon: 'pending', colour: 'text-fg-subtle' },
    failed: { icon: 'badge-failed', colour: 'text-danger-fg' },
    stopped: { icon: 'pause', colour: 'text-fg-muted' },
    'rolled-back': { icon: 'badge-rolledback', colour: 'text-attention-fg' },
};

/** What became of a release, beside the words that say it. */
export function ReleaseMark({
    state,
    size = 16,
    className,
}: {
    state: ReleaseState;
    size?: IconSize;
    className?: string;
}) {
    const { icon, colour } = marks[state];
    return <Icon name={icon} size={size} className={cn('shrink-0', colour, className)} />;
}
