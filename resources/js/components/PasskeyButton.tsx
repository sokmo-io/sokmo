import { router } from '@inertiajs/react';
import { useEffect, useRef, useState } from 'react';

import { Button } from '@/components/Button';
import { getPasskey, passkeyError, usePasskeySupport } from '@/lib/passkeys';

export function PasskeyButton({
    login = false,
    remember = false,
    disabled = false,
    primary = false,
}: {
    login?: boolean;
    /** Stay signed in on this device; only for a sign-in with the passkey alone. */
    remember?: boolean;
    disabled?: boolean;
    primary?: boolean;
}) {
    const supported = usePasskeySupport();
    const active = useRef<AbortController | null>(null);
    // The browser's own passkey prompt can wait open while the checkbox changes.
    const remembering = useRef(remember);
    remembering.current = remember;
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState('');

    async function signIn(conditional: boolean) {
        active.current?.abort();
        const controller = new AbortController();
        active.current = controller;
        setBusy(!conditional);
        setError('');
        try {
            const credential = await getPasskey(
                controller.signal,
                conditional ? 'conditional' : login ? 'login' : 'second',
            );
            if (controller.signal.aborted) return;
            setBusy(true);
            router.post('/login/passkey', login ? { credential, remember: remembering.current } : { credential }, {
                onError: (errors) => setError(errors.passkey ?? 'Couldn’t verify that passkey. Try again.'),
                onFinish: () => setBusy(false),
            });
        } catch (reason) {
            if (controller.signal.aborted) return;
            if (!conditional) setError(passkeyError(reason));
            setBusy(false);
        }
    }

    useEffect(() => {
        if (!supported || disabled) return;
        let cancelled = false;
        if (login && PublicKeyCredential.isConditionalMediationAvailable) {
            void PublicKeyCredential.isConditionalMediationAvailable()
                .then((available) => {
                    if (available && !cancelled && !active.current) void signIn(true);
                })
                .catch(() => {});
        }
        return () => {
            cancelled = true;
            active.current?.abort();
            active.current = null;
            setBusy(false);
        };
    }, [login, supported, disabled]);

    if (!supported) {
        return primary ? (
            <p className="text-ui text-fg-muted">Open this page in a browser that supports passkeys.</p>
        ) : null;
    }
    return (
        <div className="flex flex-col gap-2">
            <Button
                variant={primary ? 'primary' : 'default'}
                icon="token"
                size="lg"
                disabled={disabled}
                loading={busy}
                onClick={() => void signIn(false)}
            >
                {login ? 'Sign in with a passkey' : 'Use a passkey'}
            </Button>
            {error && (
                <p role="alert" className="text-xs text-danger-fg">
                    {error}
                </p>
            )}
        </div>
    );
}
