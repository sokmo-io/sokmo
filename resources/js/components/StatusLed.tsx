import { cn } from '@/lib/cn';
import type { Tone } from '@/lib/status';
import type { SiteStatus } from '@/types/models';

import { MarkDrawing, type MarkShape } from './marks';

/*
 * Status is told by shape as well as colour, so it reads without hue:
 *   healthy   a solid dot (muted green)
 *   moving    a ring with its top half filled (blue), turning once every 1.6 s
 *   failing   a cross (red); a diamond below 12 px, where a cross cannot be read
 *   warning   a triangle (amber)
 *   finished  a check (graphite)
 *   waiting   an empty ring
 */

const markColour: Record<Tone, string> = {
    ok: 'text-success-fg',
    warn: 'text-attention-fg',
    bad: 'text-danger-fg',
    done: 'text-done-emphasis',
    neutral: 'text-fg-subtle',
    info: 'text-info-fg',
};

const drawings: Record<Tone, MarkShape> = {
    ok: 'up',
    warn: 'look',
    bad: 'failed',
    done: 'done',
    neutral: 'waiting',
    info: 'running',
};

interface StatusMarkProps {
    tone: Tone;
    /** Pixel size of the 12 x 12 drawing. */
    size?: number;
    /** Turn a moving state (stops under reduced motion). Defaults to on for `info`. */
    pulse?: boolean;
    /** Spoken text. Without it the mark is decorative and the words beside it carry the state. */
    label?: string;
    className?: string;
}

export function StatusMark({ tone, size = 12, pulse, label, className }: StatusMarkProps) {
    const moving = pulse ?? tone === 'info';
    return (
        <svg
            viewBox="0 0 12 12"
            width={size}
            height={size}
            role={label ? 'img' : undefined}
            aria-label={label}
            aria-hidden={label ? undefined : true}
            focusable="false"
            data-mark={drawings[tone]}
            className={cn('shrink-0', markColour[tone], moving && 'motion-safe:animate-spin-slow', className)}
        >
            {label && <title>{label}</title>}
            <MarkDrawing shape={drawings[tone]} size={size} />
        </svg>
    );
}

export type LedState = 'ok' | 'busy' | 'fail' | 'idle';

const looks: Record<LedState, { tone: Tone; label: string }> = {
    ok: { tone: 'ok', label: 'Up' },
    busy: { tone: 'info', label: 'Deploying' },
    fail: { tone: 'bad', label: 'Down' },
    idle: { tone: 'neutral', label: 'Waiting' },
};

export function ledFor(status: SiteStatus): LedState {
    switch (status) {
        case 'up':
            return 'ok';
        case 'deploying':
            return 'busy';
        case 'down':
            return 'fail';
        default:
            return 'idle';
    }
}

interface StatusLedProps {
    state: LedState;
    /** Kept for older call sites: one mark is drawn either way. */
    count?: 1 | 2 | 3;
    /** Overrides the spoken status. */
    label?: string;
    className?: string;
}

/** A spoken status mark for a site or process: up, deploying, failing or waiting. */
export function StatusLed({ state, label, className }: StatusLedProps) {
    const look = looks[state];
    return <StatusMark tone={look.tone} label={label ?? look.label} className={className} />;
}
