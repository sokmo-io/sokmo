import type { ComponentProps } from 'react';

import { OnServer } from '@/components/PlaceCard';
import { PlaceMenu } from '@/components/PlaceMenu';
import { SiteMark } from '@/components/SiteMark';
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
            mark={<SiteMark site={site} size={20} />}
            foot={
                site.server_id &&
                site.server_name &&
                site.server_provider && (
                    <OnServer id={site.server_id} name={site.server_name} provider={site.server_provider} />
                )
            }
            back={back && from ? { ...back, label: siteTabLabel(from) } : (back ?? above)}
            switcher={switcher}
            items={siteParts(site).map(({ tab: part, ...item }) => ({
                ...item,
                current: part === open && (tab ? 'page' : 'within'),
                apart: part === (site.runtime === 'php' ? 'php' : site.protection ? 'protection' : 'settings'),
                visit: tab ? siteTabVisit(part) : undefined,
            }))}
        />
    );
}
