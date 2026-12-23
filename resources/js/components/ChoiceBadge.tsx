import { cn } from '@/lib/cn';

/** What Sokmo says about one of several choices. */
export type ChoiceMark = 'suggested' | 'new';

const marks: Record<ChoiceMark, { word: string; look: string }> = {
    suggested: { word: 'Suggested', look: 'border-accent-line bg-accent-muted text-accent-fg' },
    new: { word: 'New', look: 'border-info-fg/35 bg-info-muted text-info-fg' },
};

/** Stands at the right of a choice. It looks the same everywhere, so that people find it at a glance. */
export function ChoiceBadge({ mark, className }: { mark: ChoiceMark; className?: string }) {
    const { word, look } = marks[mark];
    return (
        <span
            className={cn(
                'inline-flex h-[18px] shrink-0 items-center rounded-full border px-1.5 text-[11px] leading-none font-medium whitespace-nowrap',
                look,
                className,
            )}
        >
            {word}
        </span>
    );
}
