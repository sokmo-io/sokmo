import { cn } from '@/lib/cn';
import type { Tone } from '@/lib/status';
import type { SiteStatus } from '@/types/models';

/*
 * Status is told by shape as well as colour, so it reads without hue:
 *   healthy   a solid dot (muted green)
 *   moving    a ring with its top half filled (blue), turning once every 1.6 s
 *   failing   a diamond (red)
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

export function StatusMark({ tone, size = 10, pulse, label, className }: StatusMarkProps) {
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
            className={cn('shrink-0', markColour[tone], moving && 'motion-safe:animate-spin-slow', className)}
        >
            {label && <title>{label}</title>}
            {tone === 'ok' && <circle cx="6" cy="6" r="4" fill="currentColor" />}
            {tone === 'info' && (
                <>
                    <circle cx="6" cy="6" r="4.25" fill="none" stroke="currentColor" strokeWidth="1.5" />
                    <path d="M1.75 6A4.25 4.25 0 0 1 10.25 6Z" fill="currentColor" />
                </>
            )}
            {tone === 'bad' && <path d="M6 1 11 6 6 11 1 6Z" fill="currentColor" />}
            {tone === 'warn' && (
                <path
                    d="M6 2.2 10.3 9.8H1.7Z"
                    fill="currentColor"
                    stroke="currentColor"
                    strokeWidth="1.4"
                    strokeLinejoin="round"
                />
            )}
            {tone === 'done' && (
                <path
                    d="M2.2 6.4 4.8 9 9.8 3.4"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth="1.7"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                />
            )}
            {tone === 'neutral' && (
                <circle cx="6" cy="6" r="3.75" fill="none" stroke="currentColor" strokeWidth="1.5" />
            )}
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
