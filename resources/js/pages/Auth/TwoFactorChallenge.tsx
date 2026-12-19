import { Link, useForm } from '@inertiajs/react';
import { useEffect, useRef, useState, type FormEvent } from 'react';

import { Button } from '@/components/Button';
import { Field, TextInput } from '@/components/Field';
import { Shield } from '@/components/icons';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { AuthFrame } from '@/components/AuthFrame';
import type { TwoFactorChallengePageProps } from '@/types/pages';

type Mode = 'code' | 'recovery';

interface ChallengeForm {
    code: string;
    recovery_code: string;
}

export default function TwoFactorChallenge({ errors }: TwoFactorChallengePageProps) {
    const [mode, setMode] = useState<Mode>(errors?.recovery_code ? 'recovery' : 'code');
    const form = useForm<ChallengeForm>({ code: '', recovery_code: '' });
    const formRef = useRef<HTMLFormElement>(null);
    const inputRef = useRef<HTMLInputElement>(null);
    const switched = useRef(false);
    const focusError = useFocusFirstError(formRef, form.errors);

    // After a switch, the new field gets focus (the first render uses autoFocus).
    useEffect(() => {
        if (switched.current) {
            inputRef.current?.focus();
        }
    }, [mode]);

    function toggle() {
        switched.current = true;
        form.clearErrors();
        setMode((current) => (current === 'code' ? 'recovery' : 'code'));
    }

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        if (mode === 'code') {
            const code = form.data.code.replace(/\s+/g, '');
            if (!/^\d{6}$/.test(code)) {
                form.setError('code', 'Enter the six-digit code from your authenticator app.');
                focusError();
                return;
            }
            form.transform(() => ({ code }));
        } else {
            const recovery = form.data.recovery_code.trim().toLowerCase();
            if (recovery === '') {
                form.setError('recovery_code', 'Enter one of your recovery codes, like k3v9q-2mx7d.');
                focusError();
                return;
            }
            form.transform(() => ({ recovery_code: recovery }));
        }
        form.post('/two-factor-challenge', {
            onError: () => {
                form.reset('code', 'recovery_code');
                focusError();
            },
        });
    }

    const codeError = form.errors.code ?? (mode === 'code' ? errors?.code : undefined);
    // "Too many tries" comes back on `code` whichever field was sent.
    const recoveryError = form.errors.recovery_code ?? errors?.recovery_code ?? form.errors.code;

    return (
        <AuthFrame>
            <div className="flex flex-col gap-6">
                <div className="flex flex-col gap-1.5">
                    <span
                        aria-hidden="true"
                        className="mb-2 grid size-9 place-items-center rounded-lg border border-line-strong/70 bg-subtle text-accent-fg"
                    >
                        <Shield size={16} />
                    </span>
                    <h1 id="challenge-title" className="text-display">
                        One more step
                    </h1>
                    <p className="text-[12.5px] text-pretty text-fg-muted">
                        {mode === 'code'
                            ? 'Open your authenticator app and type the six-digit code it shows for Sokmo.'
                            : 'Lost your phone? Type one of the recovery codes you saved. Each one works once.'}
                    </p>
                </div>

                <section aria-labelledby="challenge-title">
                    <form ref={formRef} onSubmit={submit} className="flex flex-col gap-4" noValidate>
                        {mode === 'code' ? (
                            <Field key="code" label="Code" error={codeError}>
                                {({ id, describedBy, invalid }) => (
                                    <TextInput
                                        ref={inputRef}
                                        id={id}
                                        name="code"
                                        mono
                                        aria-describedby={describedBy}
                                        aria-invalid={invalid}
                                        value={form.data.code}
                                        onChange={(event) => {
                                            form.setData('code', event.target.value);
                                            if (form.errors.code) {
                                                form.clearErrors('code');
                                            }
                                        }}
                                        inputMode="numeric"
                                        autoComplete="one-time-code"
                                        pattern="[0-9 ]*"
                                        maxLength={7}
                                        autoFocus
                                        required
                                        className="min-h-11 text-center text-lg tracking-[0.3em] sm:text-lg"
                                    />
                                )}
                            </Field>
                        ) : (
                            <Field key="recovery" label="Recovery code" error={recoveryError}>
                                {({ id, describedBy, invalid }) => (
                                    <TextInput
                                        ref={inputRef}
                                        id={id}
                                        name="recovery_code"
                                        mono
                                        aria-describedby={describedBy}
                                        aria-invalid={invalid}
                                        value={form.data.recovery_code}
                                        onChange={(event) => {
                                            form.setData('recovery_code', event.target.value);
                                            if (form.errors.recovery_code) {
                                                form.clearErrors('recovery_code');
                                            }
                                        }}
                                        autoComplete="off"
                                        autoCapitalize="none"
                                        spellCheck={false}
                                        maxLength={32}
                                        placeholder="k3v9q-2mx7d"
                                        autoFocus
                                        required
                                    />
                                )}
                            </Field>
                        )}
                        <Button
                            type="submit"
                            loading={form.processing}
                            loadingText="Verifying…"
                            className="mt-1 h-9 w-full justify-center"
                        >
                            Verify
                        </Button>
                    </form>
                </section>
                <div className="-mx-5 -mb-5 flex flex-col items-start gap-0.5 rounded-b-lg border-t border-line bg-subtle px-5 py-3 text-[12.5px] sm:-mx-6 sm:-mb-6 sm:px-6">
                    <button
                        type="button"
                        onClick={toggle}
                        className="min-h-8 rounded-sm font-medium text-accent-fg hover:underline hover:underline-offset-4 pointer-coarse:min-h-10"
                    >
                        {mode === 'code' ? 'Use a recovery code instead' : 'Use the code from my app'}
                    </button>
                    <Link
                        href="/login"
                        className="min-h-8 content-center rounded-sm text-fg-muted hover:text-fg hover:underline hover:underline-offset-4 pointer-coarse:min-h-10"
                    >
                        Back to sign in
                    </Link>
                </div>
            </div>
        </AuthFrame>
    );
}
