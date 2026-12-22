import { router, usePage } from '@inertiajs/react';
import { useEffect } from 'react';

import { useLivePoll } from './useLivePoll';

/**
 * A live poll for a page with the prop `sites`: each time it gets only the sites that changed since
 * the last answer, and Inertia puts them in place of the old ones. `also` are the page's other live props.
 */
export function useSitesPoll(active: boolean, interval: number, also: string[]): void {
    const { sites, sites_total, read_at } = usePage().props as {
        sites?: unknown[];
        sites_total?: number;
        read_at?: string;
    };
    const only = ['sites', 'sites_total', 'read_at', ...also];
    useLivePoll(active, interval, only, 'throttle', [], read_at ? { 'X-Sokmo-Since': read_at } : undefined);

    // Changed rows say nothing about a site that is gone. Then the list comes whole.
    const complete = sites_total === undefined || sites?.length === sites_total;
    useEffect(() => {
        if (!complete) router.reload({ only });
    }, [complete, read_at]);
}
