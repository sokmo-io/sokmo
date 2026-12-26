import { cn } from '@/lib/cn';
import { guideHref, guides, type GuideName } from '@/lib/guides';

import { ExternalLink } from './icons';

/**
 * The way from a page to its guide on the website. Always these words, on a line of its own under the text it helps
 * with, and only where somebody may be stuck: an empty page, something that does not work, a choice that is hard to
 * undo. One on a page is enough.
 */
export function GuideLink({ to, className }: { to: GuideName; className?: string }) {
    return (
        <a
            href={guideHref(to)}
            target="_blank"
            rel="noopener noreferrer"
            className={cn(
                'tap-compact group/guide inline-flex w-fit items-center gap-1 text-[12.5px] leading-[18px] whitespace-nowrap text-fg-2 hover:text-fg',
                className,
            )}
        >
            <span className="underline decoration-line-strong underline-offset-3 group-hover/guide:decoration-current">
                Read the guide<span className="sr-only"> about {guides[to].about} (opens in a new tab)</span>
            </span>
            <ExternalLink size={12} aria-hidden="true" className="shrink-0" />
        </a>
    );
}
