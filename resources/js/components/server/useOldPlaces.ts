import { router } from '@inertiajs/react';
import { useEffect } from 'react';

import { tabHref } from '@/lib/serverParts';
import type { ServerTab } from '@/types/pages';

/** Where a part of the page is now, for links from before the tabs. */
const moved: Record<string, ServerTab> = {
    '#system-title': 'updates',
    '#host-key': 'access',
    '#remove-server': 'settings',
};

export function useOldPlaces(id: string, tab: ServerTab | null) {
    useEffect(() => {
        if (tab !== 'overview') return;
        function go() {
            const place = moved[location.hash];
            if (place) router.visit(tabHref(id, place) + location.hash, { replace: true });
        }
        go();
        window.addEventListener('hashchange', go);
        return () => window.removeEventListener('hashchange', go);
    }, [id, tab]);
}
