import type { Switcher } from '@/components/CrumbSwitcher';
import { PlaceMark } from '@/components/PlaceMark';
import { SearchStatus } from '@/components/SearchStatus';
import { SiteMark } from '@/components/SiteMark';
import { loadSearchIndex, useSearchIndex } from '@/lib/searchIndex';
import { siteTabHref } from '@/lib/siteParts';
import { searchSites } from '@/lib/siteSearch';
import { lookFor, siteStatus } from '@/lib/status';
import type { PublicId } from '@/types/models';
import type { SiteTab } from '@/types/pages';

import { useFleetCounts } from './useFleetCounts';

/** With this few sites, all of them are in view and headings would only be in the way. */
const FEW = 10;

/** The menu after a site's name that goes to another site: those on the same server first. */
export function useSiteSwitcher(
    site: { id: PublicId; server_id?: PublicId },
    /** The open part. The other site opens on the same one. */
    tab: SiteTab,
): Switcher | undefined {
    const total = useFleetCounts().sites;
    const { index } = useSearchIndex();
    if (total < 2) {
        return undefined;
    }

    function find(query: string) {
        const found = searchSites(index?.sites ?? [], query);
        const near = found.filter((other) => other.server_id === site.server_id);
        const far = found.filter((other) => other.server_id !== site.server_id);
        const headed = !query.trim() && total > FEW && near.length > 0 && far.length > 0;
        // What was typed decides the order; without that, the server does.
        return (query.trim() ? found : [...near, ...far]).map((other, at) => ({
            label: other.name,
            hint: other.domain,
            href: siteTabHref(other.id, tab),
            icon: (
                <PlaceMark tone={lookFor(siteStatus, other.status).tone} small>
                    <SiteMark site={other} size={16} />
                </PlaceMark>
            ),
            current: other.id === site.id,
            group: headed ? (at < near.length ? 'On this server' : 'Other servers') : undefined,
        }));
    }

    return {
        label: 'Switch to another site',
        placeholder: 'Find a site',
        find,
        status: index ? undefined : <SearchStatus rows={Math.min(total, 7)} places />,
        onNear: () => void loadSearchIndex(),
    };
}
