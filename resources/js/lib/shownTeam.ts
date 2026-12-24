import { HttpCancelledError, HttpResponseError, type HttpClient } from '@inertiajs/core';
import { useLayoutEffect } from 'react';

import { responseStatus } from './panelHttp';

let shown: string | undefined;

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
 * Says with everything that changes something which team the page shows. The team a person works in is
 * the same on all their devices, so another one may have switched it. Then the server changes nothing,
 * and the panel opens again in the team of now.
 */
export function teamClient(client: HttpClient): HttpClient {
    return {
        async request(config) {
            if (!shown || config.method === 'get') return client.request(config);
            try {
                return await client.request({ ...config, headers: { ...config.headers, 'X-Sokmo-Team': shown } });
            } catch (error) {
                const opens = error instanceof HttpResponseError && error.response.headers['x-inertia-location'];
                // A visit follows this by itself.
                if (!opens || responseStatus(error) !== 409 || config.headers?.['X-Inertia']) throw error;
                window.location.assign(opens);
                throw new HttpCancelledError('Another team', config.url);
            }
        },
    };
}
