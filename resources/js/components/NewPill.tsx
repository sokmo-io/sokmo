import { cn } from '@/lib/cn';
import { formatNumber } from '@/lib/format';

import { Roll } from './charts/Roll';
import { ArrowDown, ArrowUp } from './icons';

/** What arrived while the reader was elsewhere in a live feed. Pressing it goes there. */
export function NewPill({
    count,
    more = false,
    noun,
    to,
    onClick,
    className,
}: {
    count: number;
    /** There are more than `count`; how many is not known. */
    more?: boolean;
    /** What the items are called, already in the right number. */
    noun: string;
    to: 'top' | 'bottom';
    onClick: () => void;
    className?: string;
}) {
    const Arrow = to === 'top' ? ArrowUp : ArrowDown;
    return (
        <button
            type="button"
            onClick={onClick}
            className={cn(
                'ui-pill ui-press inline-flex h-8 items-center gap-1.5 rounded-full bg-fg px-3 font-sans text-xs font-medium whitespace-nowrap text-canvas shadow-overlay pointer-coarse:h-11 pointer-coarse:px-4',
                className,
            )}
        >
            <Arrow size={13} aria-hidden="true" />
            <span className="trim-text nums">
                <Roll value={count} text={formatNumber(count)} />
                {more && '+'} new {noun}
            </span>
        </button>
    );
}
