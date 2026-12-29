import { router, usePage } from '@inertiajs/react';
import { useEffect } from 'react';

import { markPoll } from '@/lib/shownTeam';
import { useLivePoll } from './useLivePoll';

/**
 * A live poll for a page with the prop `sites`: each time it gets only the sites that changed since
 * the last answer, and Inertia puts them in place of the old ones. `also` are the page's other live props.
 * With `idle` it goes on at that interval while it is not `active`.
 */
export function useSitesPoll(
    active: boolean,
    interval: number,
    also: string[],
    background: 'throttle' | 'pause' = 'throttle',
    idle?: number,
): void {
    const { sites, sites_total, read_at, nights } = usePage().props as {
        sites?: unknown[];
        sites_total?: number;
        read_at?: string;
        /** The calendar of the page, where it has one: changed rows must keep to it. */
        nights?: { zone: string };
    };
    const only = ['sites', 'sites_total', 'read_at', ...also];
    const headers = read_at ? { 'X-Sokmo-Since': read_at, ...(nights && { 'X-Sokmo-Zone': nights.zone }) } : undefined;
    useLivePoll(active, interval, only, background, [], headers);
    useLivePoll(!active && idle !== undefined, idle ?? interval, only, background, [], headers);

    // Changed rows say nothing about a site that is gone. Then the list comes whole.
    const complete = sites_total === undefined || sites?.length === sites_total;
    useEffect(() => {
        if (!complete) router.reload({ only, onBefore: markPoll });
    }, [complete, read_at]);
}
