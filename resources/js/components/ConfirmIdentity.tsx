import { usePage } from '@inertiajs/react';
import { useEffect, useRef, useState, useSyncExternalStore, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput } from '@/components/Field';
import { answer, confirmWith, currentQuestion, subscribe, type Proof } from '@/lib/confirmIdentity';
import { getPasskey, passkeyError, usePasskeySupport } from '@/lib/passkeys';

/** The one "Confirm it's you" dialog. The panel opens it when a sensitive action needs it. */
export function ConfirmIdentity() {
    const question = useSyncExternalStore(subscribe, currentQuestion, () => null);
    // The form stays while the dialog closes.
    const [last, setLast] = useState(question);
    if (question && question !== last) setLast(question);

    return (
        <Dialog
            open={question !== null}
            onClose={() => question && answer(question.id, false)}
            title="Confirm it’s you"
            description="This action is sensitive. After this, Sokmo won’t ask again for 15 minutes."
        >
            {last && <ConfirmForm key={last.id} id={last.id} methods={last.methods} />}
        </Dialog>
    );
}

function ConfirmForm({ id, methods }: { id: number; methods: string[] }) {
    const { auth } = usePage().props;
    const supported = usePasskeySupport();
    const [method, setMethod] = useState<'password' | 'code'>('password');
    const [value, setValue] = useState('');
    const [error, setError] = useState('');
    const [busy, setBusy] = useState<'form' | 'passkey' | null>(null);
    const input = useRef<HTMLInputElement>(null);
    const passkey = useRef<AbortController | null>(null);
    useEffect(() => () => passkey.current?.abort(), []);
    const isCode = method === 'code';

    async function send(proof: Proof) {
        const failed = await confirmWith(proof);
        setBusy(null);
        if (failed === null) {
            answer(id, true);
            return;
        }
        setError(failed);
        setValue('');
        input.current?.focus();
    }

    function submit(event: FormEvent) {
        event.preventDefault();
        if (busy) return;
        const code = value.replace(/\s/g, '');
        if (isCode ? !/^\d{6}$/.test(code) : !value) {
            setError(isCode ? 'Enter the six-digit code from your app.' : 'Enter your password.');
            input.current?.focus();
            return;
        }
        setError('');
        setBusy('form');
        void send(isCode ? { code } : { password: value });
    }

    async function withPasskey() {
        const controller = new AbortController();
        passkey.current = controller;
        setError('');
        setBusy('passkey');
        try {
            const credential = await getPasskey(controller.signal, 'confirm');
            if (!controller.signal.aborted) await send({ credential });
        } catch (reason) {
            if (controller.signal.aborted) return;
            setBusy(null);
            setError(passkeyError(reason));
        }
    }

    function change() {
        setMethod(isCode ? 'password' : 'code');
        setValue('');
        setError('');
    }

    return (
        <form onSubmit={submit} noValidate className="flex flex-col gap-4">
            {/* Tells a password manager which account this is. */}
            <input type="text" autoComplete="username" value={auth.user?.email ?? ''} readOnly hidden />
            <Field label={isCode ? 'Code from your authenticator app' : 'Your password'} error={error || undefined}>
                {({ id: field, describedBy, invalid }) => (
                    <TextInput
                        key={method}
                        ref={input}
                        id={field}
                        data-autofocus
                        // Changing the method moves the focus; opening the dialog is up to Dialog.
                        autoFocus
                        mono={isCode}
                        type={isCode ? 'text' : 'password'}
                        name={method}
                        inputMode={isCode ? 'numeric' : undefined}
                        autoComplete={isCode ? 'one-time-code' : 'current-password'}
                        maxLength={isCode ? 7 : undefined}
                        className={isCode ? 'max-w-44 tracking-[0.2em]' : undefined}
                        aria-describedby={describedBy}
                        aria-invalid={invalid}
                        value={value}
                        onChange={(event) => setValue(event.target.value)}
                    />
                )}
            </Field>
            {(methods.includes('code') || (methods.includes('passkey') && supported)) && (
                <div className="flex flex-wrap gap-2">
                    {methods.includes('passkey') && supported && (
                        <Button
                            variant="default"
                            icon="token"
                            onClick={() => void withPasskey()}
                            loading={busy === 'passkey'}
                            disabled={busy === 'form'}
                        >
                            Use a passkey
                        </Button>
                    )}
                    {methods.includes('code') && (
                        <Button variant="default" onClick={change} disabled={busy !== null}>
                            {isCode ? 'Use your password' : 'Use a code'}
                        </Button>
                    )}
                </div>
            )}
            <ActionBar cancel={() => answer(id, false)}>
                <Button
                    type="submit"
                    variant="primary"
                    loading={busy === 'form'}
                    loadingText="Checking…"
                    disabled={busy === 'passkey'}
                >
                    Confirm
                </Button>
            </ActionBar>
        </form>
    );
}
