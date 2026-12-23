import { usePage } from '@inertiajs/react';
import { useEffect, useRef, useState, useSyncExternalStore, type FormEvent } from 'react';

import { Button } from '@/components/Button';
import { CodeInput, EMPTY_CODE } from '@/components/CodeInput';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput, ValidationMessage } from '@/components/Field';
import { Icon, type IconSource } from '@/components/Icon';
import { Fingerprint, PasswordField, PhoneCode } from '@/components/icons';
import { cn } from '@/lib/cn';
import { answer, confirmWith, currentQuestion, subscribe, type Proof } from '@/lib/confirmIdentity';
import type { Reason } from '@/lib/confirmReason';
import { getPasskey, passkeyError, usePasskeySupport } from '@/lib/passkeys';

type Method = 'passkey' | 'code' | 'password';

const WAYS: Array<{ method: Method; label: string; icon: IconSource }> = [
    { method: 'passkey', label: 'Passkey', icon: Fingerprint },
    { method: 'code', label: '2FA code', icon: PhoneCode },
    { method: 'password', label: 'Password', icon: PasswordField },
];

/** The way that worked last time in this browser. */
const LAST = 'sokmo:confirm-with';

function lastWay(): string | null {
    try {
        return localStorage.getItem(LAST);
    } catch {
        return null;
    }
}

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
            description="Sokmo won’t ask again for 15 minutes."
            closeButton
            className="w-[min(420px,calc(100vw-2rem))]"
        >
            {last && <ConfirmForm key={last.id} id={last.id} methods={last.methods} reason={last.reason} />}
        </Dialog>
    );
}

function ConfirmForm({ id, methods, reason }: { id: number; methods: string[]; reason: Reason }) {
    const { auth } = usePage().props;
    const supported = usePasskeySupport();
    const ways = WAYS.filter((way) => methods.includes(way.method) && (way.method !== 'passkey' || supported));
    const [method, setMethod] = useState<Method>(() => {
        const last = lastWay();
        return (ways.find((way) => way.method === last) ?? ways[0])?.method ?? 'password';
    });
    const [password, setPassword] = useState('');
    const [digits, setDigits] = useState(EMPTY_CODE);
    const [error, setError] = useState('');
    const [busy, setBusy] = useState(false);
    const field = useRef<HTMLInputElement>(null);
    const boxes = useRef<Array<HTMLInputElement | null>>([]);
    const passkey = useRef<AbortController | null>(null);
    useEffect(() => () => passkey.current?.abort(), []);

    async function send(proof: Proof) {
        const failed = await confirmWith(proof);
        setBusy(false);
        if (failed === null) {
            try {
                if (ways.length > 1) localStorage.setItem(LAST, method);
            } catch {
                // Without storage the first way opens next time.
            }
            answer(id, true);
            return;
        }
        setError(failed);
        setPassword('');
        setDigits(EMPTY_CODE);
        (method === 'code' ? boxes.current[0] : field.current)?.focus();
    }

    async function withPasskey() {
        const controller = new AbortController();
        passkey.current = controller;
        try {
            const credential = await getPasskey(controller.signal, 'confirm');
            if (!controller.signal.aborted) await send({ credential });
        } catch (problem) {
            if (controller.signal.aborted) return;
            setBusy(false);
            setError(passkeyError(problem));
        }
    }

    function check(proof?: Proof) {
        if (busy) return;
        setError('');
        setBusy(true);
        void (proof ? send(proof) : withPasskey());
    }

    function submit(event: FormEvent) {
        event.preventDefault();
        if (busy) return;
        if (method === 'passkey') {
            check();
        } else if (method === 'code' && !digits.every(Boolean)) {
            setError('Enter the six-digit code from your app.');
            boxes.current[digits.indexOf('')]?.focus();
        } else if (method === 'password' && !password) {
            setError('Enter your password.');
            field.current?.focus();
        } else {
            check(method === 'code' ? { code: digits.join('') } : { password });
        }
    }

    function choose(next: Method) {
        if (next === method) return;
        // The prompt of the browser may still be open.
        passkey.current?.abort();
        setBusy(false);
        setMethod(next);
        setPassword('');
        setDigits(EMPTY_CODE);
        setError('');
    }

    return (
        <form onSubmit={submit} noValidate className="flex flex-col gap-4">
            {/* Tells a password manager which account this is. */}
            <input type="text" autoComplete="username" value={auth.user?.email ?? ''} readOnly hidden />
            <p className="flex min-h-11 items-center gap-3 rounded-lg border border-line bg-sunken px-3 py-2 text-[13px] leading-[18px] font-medium text-fg">
                <span className="grid size-7 shrink-0 place-items-center rounded-md bg-raised text-fg-2">
                    <Icon name={reason.icon} size={16} />
                </span>
                {reason.text}
            </p>
            {ways.length > 1 && (
                <div
                    role="group"
                    aria-label="How to confirm"
                    className={cn('grid gap-2', ways.length === 3 ? 'grid-cols-3' : 'grid-cols-2')}
                >
                    {ways.map((way) => (
                        <button
                            key={way.method}
                            type="button"
                            aria-pressed={way.method === method}
                            disabled={busy && method !== 'passkey'}
                            onClick={() => choose(way.method)}
                            className="ui-press flex h-[68px] min-w-0 flex-col items-center justify-center gap-2 rounded-lg border border-line bg-subtle text-[12.5px] leading-4 font-medium text-fg-2 transition-colors duration-[120ms] hover:border-line-strong hover:text-fg aria-pressed:border-accent-line aria-pressed:bg-accent-muted aria-pressed:text-fg"
                        >
                            <Icon
                                name={way.icon}
                                size={20}
                                className={way.method === method ? 'text-accent-fg' : 'text-fg-muted'}
                            />
                            {way.label}
                        </button>
                    ))}
                </div>
            )}
            {/* As tall for each way, so the button below stays where it is. */}
            <div className={cn('flex flex-col', ways.length > 1 && 'min-h-[74px]')}>
                {method === 'passkey' ? (
                    <div className="flex flex-1 flex-col justify-center gap-2">
                        <div className="flex items-center gap-3.5">
                            <span
                                className={cn(
                                    'grid size-12 shrink-0 place-items-center rounded-full bg-accent-muted text-accent-fg',
                                    busy && 'motion-safe:animate-pulse',
                                )}
                            >
                                <Fingerprint size={26} strokeWidth={1.2} />
                            </span>
                            <p className="text-[12.5px] leading-[18px] text-pretty text-fg-2">
                                {busy
                                    ? 'Answer the question of your device.'
                                    : 'Use your fingerprint, your face or the PIN of your device.'}
                            </p>
                        </div>
                        {error && (
                            <div role="alert">
                                <ValidationMessage>{error}</ValidationMessage>
                            </div>
                        )}
                    </div>
                ) : (
                    <Field
                        key={method}
                        label={
                            method === 'code' ? 'Code from your authenticator app' : 'Password of your Sokmo account'
                        }
                        error={error || undefined}
                    >
                        {({ id: control, describedBy, invalid }) =>
                            method === 'code' ? (
                                <CodeInput
                                    id={control}
                                    digits={digits}
                                    inputs={boxes}
                                    invalid={invalid}
                                    describedBy={describedBy}
                                    readOnly={busy}
                                    onDigits={(next) => {
                                        setError('');
                                        setDigits(next);
                                    }}
                                    onComplete={(code) => check({ code })}
                                />
                            ) : (
                                <TextInput
                                    ref={field}
                                    id={control}
                                    data-autofocus
                                    // Choosing a way moves the focus; opening the dialog is up to Dialog.
                                    autoFocus
                                    type="password"
                                    name="password"
                                    autoComplete="current-password"
                                    aria-describedby={describedBy}
                                    aria-invalid={invalid}
                                    value={password}
                                    onChange={(event) => {
                                        setError('');
                                        setPassword(event.target.value);
                                    }}
                                />
                            )
                        }
                    </Field>
                )}
            </div>
            <Button
                type="submit"
                size="lg"
                loading={busy}
                loadingText={method === 'passkey' ? 'Waiting for your device…' : 'Checking…'}
                data-autofocus={method === 'passkey' || undefined}
            >
                {method === 'passkey' ? 'Continue with passkey' : 'Confirm'}
            </Button>
        </form>
    );
}
