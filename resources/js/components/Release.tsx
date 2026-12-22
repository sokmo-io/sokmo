import { cn } from '@/lib/cn';
import { deploymentLook, type Tone } from '@/lib/status';
import type { DeploymentStatus } from '@/types/models';

/*
 * Release lineage, drawn with the logo's two half-discs: the upper half is a
 * release, the lower half (one step to the left) is the release before it.
 *
 *   live       the upper half filled in healthy green: this is serving
 *   shipped    the upper half filled in graphite: it served, and was replaced
 *   moving     the upper half outlined in blue, pulsing
 *   failed     the upper half outlined in red: it never served
 *   rolled back the upper half outlined in amber over a filled lower half:
 *              the new release failed and the one below it was put back
 */

export type ReleaseState = 'live' | 'shipped' | 'moving' | 'failed' | 'rolled-back' | 'queued';

export function releaseState(status: DeploymentStatus, live: boolean): ReleaseState {
    switch (status) {
        case 'succeeded':
            return live ? 'live' : 'shipped';
        case 'running':
            return 'moving';
        case 'queued':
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
    deployment: { status: DeploymentStatus; restored_healthy?: boolean | null },
    live: boolean,
): { state: ReleaseState; word: string; note?: string; tone: Tone } {
    const state = releaseState(deployment.status, live);
    if (state === 'live') return { state, word: 'Serving', tone: 'ok' };
    if (state === 'shipped') return { state, word: 'Shipped', tone: 'neutral' };
    const look = deploymentLook(deployment);
    if (live && state === 'failed') return { state, word: 'Failed', note: 'current', tone: look.tone };
    const [word, note] = look.label.split(' · ');
    return { state, word, note, tone: look.tone };
}

// The mark's own geometry (Logo.tsx), in a 48 x 48 box.
const UPPER = 'M11 21A18 18 0 0 1 47 21Z';
const LOWER = 'M1 27H37A18 18 0 0 1 1 27Z';

export function ReleaseMark({
    state,
    size = 16,
    label,
    className,
}: {
    state: ReleaseState;
    size?: number;
    /** Spoken text; without it the mark is decorative. */
    label?: string;
    className?: string;
}) {
    const upper: Record<ReleaseState, { fill: string; stroke: string }> = {
        live: { fill: 'var(--color-success-fg)', stroke: 'var(--color-success-fg)' },
        shipped: { fill: 'var(--color-fg-muted)', stroke: 'var(--color-fg-muted)' },
        moving: { fill: 'none', stroke: 'var(--color-info-fg)' },
        queued: { fill: 'none', stroke: 'var(--color-line-strong)' },
        failed: { fill: 'none', stroke: 'var(--color-danger-emphasis)' },
        'rolled-back': { fill: 'none', stroke: 'var(--color-attention-fg)' },
    };
    const look = upper[state];
    return (
        <svg
            viewBox="-2 -2 52 52"
            width={size}
            height={size}
            role={label ? 'img' : undefined}
            aria-label={label}
            aria-hidden={label ? undefined : true}
            focusable="false"
            className={cn('shrink-0', state === 'moving' && 'animate-pulse-dot', className)}
        >
            <path
                d={UPPER}
                fill={look.fill}
                stroke={look.stroke}
                strokeWidth={look.fill === 'none' ? 4 : 0}
                strokeLinejoin="round"
            />
            <path
                d={LOWER}
                fill={state === 'rolled-back' ? 'var(--color-fg)' : 'none'}
                stroke={state === 'rolled-back' ? 'none' : 'var(--color-line)'}
                strokeWidth={3}
                strokeLinejoin="round"
            />
        </svg>
    );
}
