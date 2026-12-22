import { useHotkeysOn } from '@/hooks/useHotkeys';
import { cn } from '@/lib/cn';
import { keyCaps } from '@/lib/hotkeys';

/** One key cap (E): 10.5px mono caps, a hairline, radius 4, a step-up fill. */
export function Kbd({ children, className }: { children: string; className?: string }) {
    return (
        <kbd
            className={cn(
                'inline-grid h-[18px] min-w-[18px] place-items-center rounded-sm border border-line-strong/70 bg-subtle px-[5px] font-mono text-[10.5px] leading-none font-medium text-fg-muted',
                className,
            )}
        >
            {children}
        </kbd>
    );
}

/** A key or sequence as caps: "g s" → [G] [S]. Nothing while the shortcuts are off. */
export function Keys({ keys, className }: { keys: string; className?: string }) {
    if (!useHotkeysOn()) return null;
    return (
        <span className={cn('inline-flex shrink-0 items-center gap-1', className)} aria-hidden="true">
            {keyCaps(keys).map((cap, index) => (
                <Kbd key={`${cap}-${index}`}>{cap}</Kbd>
            ))}
        </span>
    );
}
