import { Link, router, useForm } from '@inertiajs/react';
import { useRef, useState } from 'react';

import { AuthFrame } from '@/components/AuthFrame';
import { Button } from '@/components/Button';
import { CantSignIn, quietLink } from '@/components/CantSignIn';
import { CodeInput, EMPTY_CODE } from '@/components/CodeInput';
import { Field, TextInput } from '@/components/Field';
import { PasskeyButton } from '@/components/PasskeyButton';
import { EmptyArt } from '@/components/illustrations';
import type { TwoFactorChallengePageProps } from '@/types/pages';

type Mode = 'code' | 'passkey' | 'another' | 'recovery' | 'locked';

export default function TwoFactorChallenge({
    errors,
    has_totp,
    has_passkey,
    has_recovery,
}: TwoFactorChallengePageProps) {
    const first = has_totp ? 'code' : 'passkey';
    const [mode, setMode] = useState<Mode>(errors?.recovery_code ? 'recovery' : first);
    const [digits, setDigits] = useState(EMPTY_CODE);
    const [error, setError] = useState(errors?.recovery_code ?? errors?.code);
    const inputs = useRef<Array<HTMLInputElement | null>>([]);
    const form = useForm({ code: '', recovery_code: '' });

    function changeMode(next: Mode) {
        setMode(next);
        setError(undefined);
        setDigits(EMPTY_CODE);
        form.reset();
    }

    function verify(code: string) {
        if (form.processing) return;
        const recovery = form.data.recovery_code.trim().toLowerCase();
        if (mode === 'code' && code.length !== 6) {
            setError('Enter all six digits.');
            inputs.current[digits.indexOf('')]?.focus();
            return;
        }
        if (mode === 'recovery' && !recovery) {
            setError('Enter one of your recovery codes.');
            return;
        }
        form.transform(() => (mode === 'code' ? { code } : { recovery_code: recovery }));
        form.post('/two-factor-challenge', {
            onError: (messages) => {
                setError(messages.recovery_code ?? messages.code);
                setDigits(EMPTY_CODE);
                form.reset();
                inputs.current[0]?.focus();
            },
        });
    }

    const code = mode === 'code';
    const recovery = mode === 'recovery';
    if (mode === 'locked') {
        return (
            <AuthFrame features={false}>
                <CantSignIn lostSecondFactor onBack={() => router.visit('/login')} />
            </AuthFrame>
        );
    }
    return (
        <AuthFrame features={false}>
            <div className="flex flex-col gap-5">
                <div className="flex flex-col items-center gap-2 text-center">
                    <div className="mb-2">
                        <EmptyArt
                            name={code ? 'verify' : mode === 'passkey' ? 'passkey' : recovery ? 'recovery' : 'verify'}
                        />
                    </div>
                    <h1 id="challenge-title" className="text-display">
                        {mode === 'another' ? 'Another method' : "Verify it's you"}
                    </h1>
                    <p className="text-[13px] leading-relaxed text-pretty text-fg-muted">
                        {code
                            ? 'Enter the 6-digit code from your authenticator app. It changes every 30 seconds.'
                            : recovery
                              ? 'Enter a recovery code you saved when you set up two-factor sign-in. Each code works once.'
                              : mode === 'passkey'
                                ? 'Use a passkey saved for this account to finish signing in.'
                                : 'Choose how to verify your account.'}
                    </p>
                </div>

                {(code || recovery) && (
                    <form
                        aria-labelledby="challenge-title"
                        className="flex flex-col gap-4"
                        noValidate
                        onSubmit={(event) => {
                            event.preventDefault();
                            verify(digits.join(''));
                        }}
                    >
                        {code ? (
                            <div className="flex flex-col gap-2">
                                <CodeInput
                                    digits={digits}
                                    inputs={inputs}
                                    invalid={Boolean(error)}
                                    describedBy={error ? 'code-error' : undefined}
                                    readOnly={form.processing}
                                    onDigits={(next) => {
                                        setError(undefined);
                                        setDigits(next);
                                    }}
                                    onComplete={verify}
                                />
                                {error && (
                                    <p id="code-error" role="alert" className="text-xs text-danger-fg">
                                        {error}
                                    </p>
                                )}
                            </div>
                        ) : (
                            <Field label="Recovery code" error={error}>
                                {({ id, describedBy, invalid }) => (
                                    <TextInput
                                        id={id}
                                        name="recovery_code"
                                        mono
                                        aria-describedby={describedBy}
                                        aria-invalid={invalid}
                                        value={form.data.recovery_code}
                                        onChange={(event) => {
                                            form.setData('recovery_code', event.target.value);
                                            setError(undefined);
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
                        <Button type="submit" loading={form.processing} loadingText="Verifying">
                            Verify
                        </Button>
                    </form>
                )}

                {code && (has_passkey || has_recovery) && (
                    <div className="flex items-center gap-3 text-xs text-fg-subtle before:h-px before:flex-1 before:bg-line after:h-px after:flex-1 after:bg-line">
                        or
                    </div>
                )}
                <div className="flex flex-col gap-2">
                    {has_passkey && !recovery && (
                        <PasskeyButton primary={mode === 'passkey'} disabled={form.processing} />
                    )}
                    {mode === 'another' && has_recovery && (
                        <Button variant="default" onClick={() => changeMode('recovery')}>
                            Use a recovery code
                        </Button>
                    )}
                    {mode === 'another' || recovery ? (
                        <Button
                            variant="invisible"
                            disabled={form.processing}
                            onClick={() => changeMode(recovery ? 'another' : first)}
                        >
                            Back
                        </Button>
                    ) : (
                        (has_recovery || (has_passkey && code)) && (
                            <Button
                                variant="invisible"

                                disabled={form.processing}
                                onClick={() => changeMode('another')}
                            >
                                Use another method
                            </Button>
                        )
                    )}
                    <div className="flex flex-wrap items-center justify-center gap-x-3">
                        <Link href="/login" className={quietLink}>
                            Back to sign in
                        </Link>
                        <button type="button" className={quietLink} onClick={() => changeMode('locked')}>
                            Can’t sign in?
                        </button>
                    </div>
                </div>
            </div>
        </AuthFrame>
    );
}
