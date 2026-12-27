import { router } from '@inertiajs/react';
import { useState } from 'react';

/** Starts the setup of an authenticator app, or goes on with the one that waits for a confirmation. */
export function useStartSetup(paused: boolean, onStart?: () => void) {
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);

    function start() {
        router.post(
            paused ? '/settings/two-factor/continue' : '/settings/two-factor',
            {},
            {
                preserveScroll: true,
                onStart: () => {
                    setBusy(true);
                    setError(null);
                    onStart?.();
                },
                onError: (failed) => setError(Object.values(failed)[0] ?? 'Couldn’t start the setup.'),
                onFinish: () => setBusy(false),
            },
        );
    }

    return { start, busy, error };
}
