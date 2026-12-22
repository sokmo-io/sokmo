import { UNKNOWN } from '@/lib/format';

/** A value nobody knows: an em dash to look at, words for screen readers. A real zero is never this. */
export function Unknown({ label = 'Not known' }: { label?: string }) {
    return (
        <span className="text-fg-subtle" title={label}>
            <span aria-hidden="true">{UNKNOWN}</span>
            <span className="sr-only">{label}</span>
        </span>
    );
}
