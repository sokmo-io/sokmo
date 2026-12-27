import { router } from '@inertiajs/react';
import { useCallback, useEffect, useRef, useState } from 'react';

import { siteTabAsks } from '@/lib/siteParts';
import type { Readiness } from '@/lib/siteReadiness';
import type { SiteTab } from '@/types/pages';

export interface SiteSetup {
    /** Somebody asked for it, and the page still has the state from before. */
    asked: boolean;
    starting: boolean;
    error: string | null;
    /** With `restartHost`, the database on that server restarts first. */
    run: (restartHost?: string) => void;
}

/** Runs the setup of a site again, and reads the tab once more when a setup ends. */
export function useSiteSetup(siteId: string, tab: SiteTab, state: Readiness): SiteSetup {
    const { setup, setupBusy } = state;
    const [starting, setStarting] = useState(false);
    const [error, setError] = useState<string | null>(null);
    // Until a worker takes the setup, the page still has the state from before.
    const [asked, setAsked] = useState(0);

    useEffect(() => {
        if (asked === 0) return;
        const timer = setTimeout(() => setAsked(0), setupBusy ? 0 : 300_000);
        return () => clearTimeout(timer);
    }, [asked, setupBusy]);

    // The answer to a retry leaves out what a tab reads from the server, and a setup that ends can bring
    // what the tab did not have, such as the logins of the database.
    const readTabAgain = useCallback(() => {
        const only = [...siteTabAsks(tab), ...(tab === 'database' ? ['database', 'database_disk'] : [])];
        if (only.length > 0) router.reload({ only });
    }, [tab]);
    const before = useRef(setup);
    useEffect(() => {
        const was = before.current;
        before.current = setup;
        // A short setup can run between two polls, so the state in the middle may never show.
        if (was !== setup && !setupBusy) readTabAgain();
    }, [setup, setupBusy, readTabAgain]);

    function run(restartHost?: string) {
        router.post(
            restartHost ? `/servers/${restartHost}/maintenance` : `/sites/${siteId}/setup`,
            restartHost ? { operation: 'restart_postgres', retry_site: siteId } : {},
            {
                preserveScroll: true,
                onStart: () => {
                    setStarting(true);
                    setError(null);
                },
                onSuccess: () => {
                    setAsked((times) => times + 1);
                    readTabAgain();
                },
                onError: (errors) => setError(Object.values(errors)[0] ?? 'Couldn’t start the setup.'),
                onFinish: () => setStarting(false),
            },
        );
    }
    return { asked: asked > 0, starting, error, run };
}
