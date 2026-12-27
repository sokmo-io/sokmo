import { router } from '@inertiajs/react';
import { useState } from 'react';

import type { PublicId } from '@/types/models';
import type { SiteShowPageProps } from '@/types/pages';

type Target = SiteShowPageProps['rollback_target'];

export interface SiteRollback {
    /** What the dialog asks about. */
    target: Target;
    ask: (target: Target) => void;
    busy: boolean;
    /** What the server said to the last try, by field. */
    errors: Record<string, string | undefined>;
    /** Says that there is nothing to go back to. */
    refuse: () => void;
    run: () => void;
}

export function useSiteRollback(siteId: PublicId): SiteRollback {
    const [target, ask] = useState<Target>(null);
    const [busy, setBusy] = useState(false);
    const [errors, setErrors] = useState<Record<string, string | undefined>>({});

    function run() {
        if (!target || busy) return;
        const { release_id, live_id, sha } = target;
        setBusy(true);
        setErrors({});
        router.post(
            `/sites/${siteId}/rollback`,
            { release_id, live_id, sha },
            {
                onError: setErrors,
                onFinish: () => {
                    setBusy(false);
                    ask(null);
                },
            },
        );
    }
    const refuse = () => setErrors({ release_id: 'No previous healthy release is available.' });
    return { target, ask, busy, errors, refuse, run };
}
