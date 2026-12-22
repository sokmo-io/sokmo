import { cn } from '@/lib/cn';

/**
 * One line of text that is still on its way. It sits in the element that will hold the text, so the line keeps
 * its height, and shows only after 300 ms. Give it a width, and say what loads in a `role="status"` once.
 */
export function Skeleton({ className }: { className?: string }) {
    return (
        <span
            aria-hidden="true"
            data-skeleton=""
            className={cn('ui-skeleton inline-block h-[0.75em] max-w-full rounded-sm bg-fg/12', className)}
        />
    );
}
