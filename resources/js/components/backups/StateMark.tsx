import { Icon, type IconSource } from '@/components/Icon';
import { Check, Minus, Ring, Shield, X, type IconSize } from '@/components/icons';
import { nightWords } from '@/lib/backups';
import { cn } from '@/lib/cn';
import { toneText } from '@/lib/status';

import type { MarkState } from './NightMark';

/** A sign for each state, so that nobody needs its colour. A night that nobody knows has an empty box. */
export const signs: Record<MarkState, IconSource | null> = {
    saved: Check,
    tested: Shield,
    failed: X,
    missed: Minus,
    running: 'backup',
    due: Ring,
    skipped: Minus,
    idle: Ring,
    unknown: null,
};

/** The sign of a copy, a night or a test in a line of text. `NightMark` is for pictures of very many of them. */
export function StateMark({ state, size = 16, className }: { state: MarkState; size?: IconSize; className?: string }) {
    const sign = signs[state] ?? 'pending';
    const ink =
        state === 'skipped' || state === 'idle' || state === 'unknown'
            ? 'text-fg-muted'
            : toneText[nightWords[state].tone];
    return <Icon name={sign} size={size} className={cn('shrink-0', ink, className)} />;
}
