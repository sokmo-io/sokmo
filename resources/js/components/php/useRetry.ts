import { router } from '@inertiajs/react';
import { useState } from 'react';

import type { PublicId } from '@/types/models';

/**
 * Installs the newest packages of extensions that PHP does not load, and tries them. There is no question first:
 * the live site only changes after a trial that worked, and the progress stands on the PHP page.
 */
export function useRetry(siteId: PublicId) {
    const [sending, setSending] = useState<string[]>([]);
    const [refused, setRefused] = useState<{ ids: string[]; why: string } | null>(null);

    function retry(ids: string[]) {
        router.put(
            `/sites/${siteId}/php-extensions`,
            { again: ids },
            {
                preserveScroll: true,
                onStart: () => {
                    setSending(ids);
                    setRefused(null);
                },
                onError: (errors) =>
                    setRefused({ ids, why: Object.values(errors)[0] ?? 'Couldn’t start. Try once more.' }),
                onFinish: () => setSending([]),
            },
        );
    }
    return { retry, sending, refused };
}
