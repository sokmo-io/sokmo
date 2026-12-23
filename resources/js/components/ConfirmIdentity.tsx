import { usePage } from '@inertiajs/react';
import { useEffect, useRef, useState, useSyncExternalStore, type FormEvent } from 'react';

import { Button } from '@/components/Button';
import { CodeInput, EMPTY_CODE } from '@/components/CodeInput';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput, ValidationMessage } from '@/components/Field';
import { Icon, type IconSource } from '@/components/Icon';
import { Spinner } from '@/components/Spinner';
import { useShownBusy } from '@/hooks/useShownBusy';
import { ChevronRight } from '@/components/icons';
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
            description="Sokmo asks before sensitive actions. It won’t ask again for 15 minutes."
            closeButton
        >
            {last && <ConfirmForm key={last.id} id={last.id} methods={last.methods} />}
        </Dialog>
    );
}

function ConfirmForm({ id, methods }: { id: number; methods: string[] }) {
    const { auth } = usePage().props;
    const supported = usePasskeySupport();
    const [method, setMethod] = useState<'password' | 'code'>('password');
    const [password, setPassword] = useState('');
    const [digits, setDigits] = useState(EMPTY_CODE);
    const [error, setError] = useState('');
    const [passkeyFailed, setPasskeyFailed] = useState('');
    const [busy, setBusy] = useState<'form' | 'passkey' | null>(null);
    const field = useRef<HTMLInputElement>(null);
    const boxes = useRef<Array<HTMLInputElement | null>>([]);
    const passkey = useRef<AbortController | null>(null);
    useEffect(() => () => passkey.current?.abort(), []);
    const isCode = method === 'code';
    const hasPasskey = methods.includes('passkey') && supported;
    const hasCode = methods.includes('code');

    async function send(proof: Proof) {
        const failed = await confirmWith(proof);
        setBusy(null);
        if (failed === null) {
            answer(id, true);
            return;
        }
        if ('credential' in proof) {
            setPasskeyFailed(failed);
            return;
        }
        setError(failed);
        setPassword('');
        setDigits(EMPTY_CODE);
        (isCode ? boxes.current[0] : field.current)?.focus();
    }

    function check(proof: Proof) {
        if (busy) return;
        setError('');
        setPasskeyFailed('');
        setBusy('form');
        void send(proof);
    }

    function submit(event: FormEvent) {
        event.preventDefault();
        if (busy) return;
        if (isCode && !digits.every(Boolean)) {
            setError('Enter the six-digit code from your app.');
            boxes.current[digits.indexOf('')]?.focus();
        } else if (!isCode && !password) {
            setError('Enter your password.');
            field.current?.focus();
        } else {
            check(isCode ? { code: digits.join('') } : { password });
        }
    }

    async function withPasskey() {
        const controller = new AbortController();
        passkey.current = controller;
        setError('');
        setPasskeyFailed('');
        setBusy('passkey');
        try {
            const credential = await getPasskey(controller.signal, 'confirm');
            if (!controller.signal.aborted) await send({ credential });
        } catch (reason) {
            if (controller.signal.aborted) return;
            setBusy(null);
            setPasskeyFailed(passkeyError(reason));
        }
    }

    function change() {
        setMethod(isCode ? 'password' : 'code');
        setPassword('');
        setDigits(EMPTY_CODE);
        setError('');
        setPasskeyFailed('');
    }

    return (
        <form onSubmit={submit} noValidate className="flex flex-col gap-4">
            {/* Tells a password manager which account this is. */}
            <input type="text" autoComplete="username" value={auth.user?.email ?? ''} readOnly hidden />
            <Field label={isCode ? 'Code from your authenticator app' : 'Password'} error={error || undefined}>
                {({ id: control, describedBy, invalid }) =>
                    isCode ? (
                        <CodeInput
                            id={control}
                            digits={digits}
                            inputs={boxes}
                            invalid={invalid}
                            describedBy={describedBy}
                            readOnly={busy !== null}
                            onDigits={(next) => {
                                setError('');
                                setDigits(next);
                            }}
                            onComplete={(code) => check({ code })}
                        />
                    ) : (
                        // With this room it is as tall as the code boxes, so changing the method moves nothing.
                        <div className={hasCode && !invalid ? 'pb-4' : undefined}>
                            <TextInput
                                ref={field}
                                id={control}
                                data-autofocus
                                // Changing the method moves the focus; opening the dialog is up to Dialog.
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
                        </div>
                    )
                }
            </Field>
            <Button type="submit" loading={busy === 'form'} loadingText="Checking…" disabled={busy === 'passkey'}>
                Confirm
            </Button>
            {(hasPasskey || hasCode) && (
                <div className="-mx-4 -mb-4 flex flex-col gap-0.5 border-t border-line bg-sunken p-2 sm:-mx-5 sm:-mb-5 sm:px-3">
                    {hasPasskey && (
                        <OtherWay
                            icon="token"
                            onClick={() => void withPasskey()}
                            busy={busy === 'passkey'}
                            disabled={busy !== null}
                        >
                            Use a passkey
                        </OtherWay>
                    )}
                    {hasCode && (
                        <OtherWay icon={isCode ? 'https' : 'firewall'} onClick={change} disabled={busy !== null}>
                            {isCode ? 'Use your password' : 'Use your authenticator app'}
                        </OtherWay>
                    )}
                    {passkeyFailed && (
                        <div role="alert" className="px-2 py-1.5">
                            <ValidationMessage>{passkeyFailed}</ValidationMessage>
                        </div>
                    )}
                </div>
            )}
        </form>
    );
}

function OtherWay({
    icon,
    onClick,
    busy = false,
    disabled,
    children,
}: {
    icon: IconSource;
    onClick: () => void;
    busy?: boolean;
    disabled: boolean;
    children: string;
}) {
    const spins = useShownBusy(busy);
    return (
        <button
            type="button"
            onClick={onClick}
            disabled={disabled}
            aria-busy={busy || undefined}
            className="flex h-9 w-full items-center gap-2.5 rounded-md px-2 text-left text-[12.5px] font-medium text-fg-2 transition-colors duration-[120ms] hover:bg-hover hover:text-fg disabled:pointer-events-none disabled:opacity-60 pointer-coarse:h-11"
        >
            {spins ? <Spinner size={16} /> : <Icon name={icon} size={16} className="text-fg-muted" />}
            <span className="flex-1">{children}</span>
            <ChevronRight size={14} aria-hidden="true" className="text-fg-subtle" />
        </button>
    );
}
