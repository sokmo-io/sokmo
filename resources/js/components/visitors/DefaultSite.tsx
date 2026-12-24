import { Link } from '@inertiajs/react';

import { Globe } from '@/components/icons';
import { cn } from '@/lib/cn';
import { tabHref } from '@/lib/serverParts';
import type { SiteDetail } from '@/types/models';

import { AnswerPicture } from './Pictures';

/** The mark of a site that visitors without a site see. */
export function DefaultMark({ className }: { className?: string }) {
    return (
        <span
            title="Visitors without a site see it"
            className={cn(
                'inline-flex h-4 shrink-0 items-center gap-1 rounded-full bg-raised px-1.5 text-[10.5px] leading-none font-medium text-fg-2',
                className,
            )}
        >
            <Globe size={10} aria-hidden="true" className="shrink-0" />
            Default site<span className="sr-only">: visitors without a site see it</span>
        </span>
    );
}

/** Who sees this site although they asked for something else. */
export function whoSees(questions: NonNullable<SiteDetail['default_for']>, site = 'it'): string {
    if (questions.length > 1) return `People at the IP address, or at a domain without a site, see ${site}`;
    return questions[0] === 'address'
        ? `People who open the IP address see ${site}`
        : `People at a domain without a site see ${site}`;
}

/** Below the domains of a site: it answers for its server too. */
export function DefaultSiteRow({ site }: { site: SiteDetail }) {
    const answers = site.default_for ?? [];
    if (answers.length === 0) return null;
    return (
        <div className="flex items-center gap-3 border-t border-line px-4 py-3">
            <AnswerPicture answer="site" className="h-8 w-12" />
            <p className="min-w-0 flex-1">
                <span className="block text-[13px] leading-5 font-medium text-fg">
                    The default site{site.server_name && ` of ${site.server_name}`}
                </span>
                <span className="block text-[12px] leading-4 text-pretty text-fg-muted">{whoSees(answers)}</span>
            </p>
            {site.server_id && (
                <Link
                    href={`${tabHref(site.server_id, 'settings')}#visitors`}
                    className="tap-compact shrink-0 rounded-sm text-[12.5px] text-accent-fg underline-offset-4 hover:underline pointer-coarse:-my-2.5 pointer-coarse:py-2.5"
                >
                    Change<span className="sr-only"> what visitors without a site see</span>
                </Link>
            )}
        </div>
    );
}
