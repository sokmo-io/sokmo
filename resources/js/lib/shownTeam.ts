import { HttpCancelledError, HttpResponseError, type HttpClient, type PendingVisit } from '@inertiajs/core';
import { useLayoutEffect } from 'react';

import { responseStatus } from './panelHttp';
import { leavePage } from './workspace';

const POLL = 'X-Sokmo-Poll';
let shown: string | undefined;

/** Tells a request that the page makes by itself from one that a person asked for. */
export function markPoll(visit: PendingVisit) {
    visit.headers[POLL] = 'true';
}

/**
 * Remembers which team the page shows, from the moment it is on the screen. While the next page is still
 * loading, the one before it is there and can be used.
 */
export function useShownTeam(team: string | undefined) {
    useLayoutEffect(() => {
        shown = team;
        return () => {
            shown = undefined;
        };
    }, [team]);
}

/**
 * Says with each change and each poll which team the page shows. The team a person works in is the same on
 * all their devices, so another one may have switched it. Then the server changes and tells nothing, and the
 * panel opens again in the team of now. A visit says nothing: its answer can offer to switch back.
 */
export function teamClient(client: HttpClient): HttpClient {
    return {
        async request(config) {
            const team = shown;
            const poll = config.method === 'get' && config.headers?.[POLL] === 'true';
            if (!team || (config.method === 'get' && !poll)) return client.request(config);
            const cancelled = () => new HttpCancelledError('Another team', config.url);
            try {
                const response = await client.request({
                    ...config,
                    headers: { ...config.headers, 'X-Sokmo-Team': team },
                });
                // The next page opened while this one was on its way.
                if (poll && team !== shown) throw cancelled();
                return response;
            } catch (error) {
                const opens = error instanceof HttpResponseError && error.response.headers['x-inertia-location'];
                if (!opens || responseStatus(error) !== 409) throw error;
                if (poll && team !== shown) throw cancelled();
                if (poll && opens === '/') leavePage();
                // A visit follows this by itself.
                else if (config.headers?.['X-Inertia']) throw error;
                else window.location.assign(opens);
                throw cancelled();
            }
        },
    };
}
