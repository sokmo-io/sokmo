import { ExternalLink } from '@/components/icons';
import { SiteMark } from '@/components/SiteMark';
import { cn } from '@/lib/cn';
import type { SiteDetail } from '@/types/models';

/** The address of a site, opened in a new tab. */
export function SiteAddress({ site, className }: { site: SiteDetail; className?: string }) {
    return (
        <a
            href={`https://${site.domain}`}
            target="_blank"
            rel="noopener noreferrer"
            title={`Open ${site.domain} in a new tab`}
            className={cn(
                'tap-compact inline-flex max-w-full min-w-0 items-center gap-2 text-fg-muted underline-offset-4 hover:text-fg hover:underline pointer-coarse:min-h-7 pointer-coarse:py-1.5',
                className,
            )}
        >
            {site.favicon_url && <SiteMark site={site} size={16} />}
            <span className="min-w-0 max-lg:[overflow-wrap:anywhere] lg:-my-1 lg:truncate lg:py-1">{site.domain}</span>
            <ExternalLink size={14} aria-hidden="true" className="shrink-0" />
            <span className="sr-only"> (opens in a new tab)</span>
        </a>
    );
}
