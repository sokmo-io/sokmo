import { router } from '@inertiajs/react';
import { useEffect, useState } from 'react';

/**
 * True while a visit is on its way (a filter, another page). Polls that are still out are cancelled then:
 * one that answers after the visit would put the old list back.
 */
export function useLeaving(): boolean {
    const [leaving, setLeaving] = useState(false);
    useEffect(() => {
        const offStart = router.on('start', ({ detail: { visit } }) => {
            if (visit.async) return;
            setLeaving(true);
            router.cancelAll({ sync: false, prefetch: false });
        });
        const offFinish = router.on('finish', ({ detail: { visit } }) => {
            if (!visit.async) setLeaving(false);
        });
        return () => {
            offStart();
            offFinish();
        };
    }, []);
    return leaving;
}
