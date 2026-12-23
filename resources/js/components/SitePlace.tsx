import type { ComponentProps } from 'react';

import { PlaceMenu } from '@/components/PlaceMenu';
import { useSiteSwitcher } from '@/hooks/useSiteSwitcher';
import { siteLook, siteParts, siteTabAt, siteTabHref, siteTabLabel, siteTabVisit } from '@/lib/siteParts';
import type { SiteDetail } from '@/types/models';
import type { SiteTab } from '@/types/pages';

/** The menu of a site, also beside one of its deploys. */
export function SitePlace({
    site,
    tab,
    back,
}: {
    site: SiteDetail;
    /** The open part, or null on a page below Deployments. */
    tab: SiteTab | null;
    back: ComponentProps<typeof PlaceMenu>['back'] | null;
}) {
    const open = tab ?? 'deployments';
    const switcher = useSiteSwitcher(site, open);
    const above = tab
        ? { href: '/sites', label: 'Sites' }
        : { href: siteTabHref(site.id, open), label: siteTabLabel(open) };
    // The name stands right below: Back says which part of the site it goes to.
    const from = back && siteTabAt(site.id, back.href);
    return (
        <PlaceMenu
            kind="This site"
            name={site.name}
            look={siteLook(site)}
            back={back && from ? { ...back, label: siteTabLabel(from) } : (back ?? above)}
            switcher={switcher}
            items={siteParts(site).map(({ tab: part, ...item }) => ({
                ...item,
                current: part === open && (tab ? 'page' : 'within'),
                apart: part === (site.runtime === 'php' ? 'php' : 'settings'),
                visit: tab ? siteTabVisit(part) : undefined,
            }))}
        />
    );
}
