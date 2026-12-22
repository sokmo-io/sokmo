import { router } from '@inertiajs/react';
import { useCallback, useEffect, useState } from 'react';

/** Asks for a prop that the server only sends on request, once it is wanted and not there yet. */
export function useOnDemand(prop: string | undefined, there: boolean): { failed: boolean; retry: () => void } {
    const [failed, setFailed] = useState(false);
    const load = useCallback(() => {
        setFailed(false);
        if (!prop) return;
        const fail = () => setFailed(true);
        router.reload({ only: [prop], preserveErrors: true, onNetworkError: fail, onHttpException: fail });
    }, [prop]);
    useEffect(() => {
        if (!there) load();
    }, [there, load]);
    return { failed: failed && !there, retry: load };
}
