import { cn } from '@/lib/cn';

/** Beside the one choice that Sokmo suggests. It looks the same everywhere, so that people find it at a glance. */
export function Suggested({ className }: { className?: string }) {
    return (
        <span
            className={cn(
                'inline-flex h-[18px] shrink-0 items-center rounded-full border border-accent-line bg-accent-muted px-1.5 align-middle text-[11px] leading-none font-medium whitespace-nowrap text-accent-fg',
                className,
            )}
        >
            Suggested
        </span>
    );
}
