import { cn } from '@/lib/cn';
import type { SiteStatus } from '@/types/models';

export type LedState = 'ok' | 'busy' | 'fail' | 'idle';

const looks: Record<LedState, { color: string; motion: string; label: string }> = {
    ok: { color: 'bg-success-emphasis', motion: '', label: 'up' },
    busy: { color: 'bg-attention-emphasis', motion: 'motion-safe:animate-pulse-dot', label: 'deploying' },
    fail: { color: 'bg-danger-emphasis', motion: '', label: 'failing' },
    idle: { color: 'bg-fg-subtle', motion: '', label: 'waiting' },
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
    /** Kept for older call sites: one dot is drawn either way. */
    count?: 1 | 2 | 3;
    /** Overrides the spoken status. */
    label?: string;
    className?: string;
}

/**
 * A status dot: green when up, amber and slowly pulsing while deploying, red
 * when failing, grey while waiting. The pulse stops under reduced motion.
 */
export function StatusLed({ state, label, className }: StatusLedProps) {
    const look = looks[state];
    return (
        <span
            role="img"
            aria-label={label ?? look.label}
            className={cn('inline-block size-2 shrink-0 rounded-full', look.color, look.motion, className)}
        />
    );
}
