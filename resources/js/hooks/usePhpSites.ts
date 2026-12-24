import { router } from '@inertiajs/react';
import { useRef, useState } from 'react';

import type { PhpChoices, PhpFilter } from '@/types/pages';

interface Asked {
    extension: string;
    values: string;
}

export interface PhpSites {
    /** What the list is filtered by now. */
    filter: PhpFilter | null;
    choices: PhpChoices | null;
    /** What somebody chose, also while its sites are on their way. */
    asked: Asked;
    /** Changes one of them or both. Empty takes it off. */
    set: (next: Partial<Asked>) => void;
}

/** `?extension=` and `?php=` on the list of sites. The server knows which sites match, so a choice is a visit. */
export function usePhpSites(filter: PhpFilter | null = null, choices: PhpChoices | null = null): PhpSites {
    const [going, setGoing] = useState<Asked | null>(null);
    // Two filters can go off in one press, before the page draws again.
    const last = useRef<Asked | null>(null);
    const now = { extension: filter?.extension?.id ?? '', values: filter?.values ?? '' };

    function set(next: Partial<Asked>) {
        const asked = { ...(last.current ?? now), ...next };
        last.current = asked;
        setGoing(asked);
        const url = new URL(window.location.href);
        for (const [name, value] of [
            ['extension', asked.extension],
            ['php', asked.values],
        ]) {
            if (value) url.searchParams.set(name, value);
            else url.searchParams.delete(name);
        }
        router.get(
            url.pathname + url.search,
            {},
            {
                only: ['sites', 'sites_total', 'read_at', 'php_filter', 'projects_hint'],
                preserveState: true,
                preserveScroll: true,
                replace: true,
                onFinish: () => {
                    // A newer choice took this one's place.
                    if (last.current !== asked) return;
                    last.current = null;
                    setGoing(null);
                },
            },
        );
    }

    return { filter, choices, asked: going ?? now, set };
}
