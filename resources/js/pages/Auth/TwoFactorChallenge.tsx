import { Link, useForm } from '@inertiajs/react';
import { useRef, useState } from 'react';

import { AuthFrame } from '@/components/AuthFrame';
import { Button } from '@/components/Button';
import { Field, TextInput } from '@/components/Field';
import { PasskeyButton } from '@/components/PasskeyButton';
import { glyph, Shield } from '@/components/icons';
import { cn } from '@/lib/cn';
import type { TwoFactorChallengePageProps } from '@/types/pages';

const Phone = glyph(
    'Phone',
    <>
        <rect x="3.5" y="1.25" width="9" height="13.5" rx="2" />
        <path d="M7 12.25h2" />
    </>,
);

type Mode = 'code' | 'passkey' | 'another' | 'recovery';
const empty = ['', '', '', '', '', ''];

export default function TwoFactorChallenge({
    errors,
    has_totp,
    has_passkey,
    has_recovery,
}: TwoFactorChallengePageProps) {
    const first = has_totp ? 'code' : 'passkey';
    const [mode, setMode] = useState<Mode>(errors?.recovery_code ? 'recovery' : first);
    const [digits, setDigits] = useState(empty);
    const [error, setError] = useState(errors?.recovery_code ?? errors?.code);
    const inputs = useRef<Array<HTMLInputElement | null>>([]);
    const form = useForm({ code: '', recovery_code: '' });

    function changeMode(next: Mode) {
        setMode(next);
        setError(undefined);
        setDigits(empty);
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
                setDigits(empty);
                form.reset();
                inputs.current[0]?.focus();
            },
        });
    }

    function enter(index: number, value: string) {
        if (form.processing) return;
        const text = value.replace(/\s/g, '');
        if (/^\d{6}$/.test(text)) {
            setError(undefined);
            setDigits(text.split(''));
            inputs.current[5]?.focus();
            verify(text);
        } else if (/^\d?$/.test(text)) {
            setError(undefined);
            const next = digits.map((digit, i) => (i === index ? text : digit));
            setDigits(next);
            if (text) inputs.current[index + 1]?.focus();
            // The sixth digit sends the code, as a paste does: no extra tap on Verify.
            if (text && next.every(Boolean)) verify(next.join(''));
        }
    }

    const code = mode === 'code';
    const recovery = mode === 'recovery';
    return (
        <AuthFrame features={false}>
            <div className="flex flex-col gap-5">
                <div className="flex flex-col items-center gap-2 text-center">
                    <span className="mb-1 grid size-10 place-items-center rounded-lg border border-line bg-subtle text-fg-2">
                        {code ? <Phone size={20} /> : <Shield size={20} />}
                    </span>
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
                                <div
                                    role="group"
                                    aria-label="Authenticator code"
                                    className={cn('flex items-center gap-1.5 sm:gap-2', error && 'otp-error')}
                                >
                                    {digits.map((digit, index) => (
                                        <input
                                            key={index}
                                            ref={(el) => {
                                                inputs.current[index] = el;
                                            }}
                                            aria-label={`Digit ${index + 1} of 6`}
                                            aria-describedby={error ? 'code-error' : undefined}
                                            aria-invalid={Boolean(error)}
                                            className={cn(
                                                'h-12 min-w-0 flex-1 rounded-md border border-line-strong bg-control text-center font-mono text-xl text-fg focus:border-accent-line focus:outline-2 focus:outline-offset-1 focus:outline-accent-line aria-invalid:border-danger-line',
                                                index === 3 && 'ml-2',
                                            )}
                                            inputMode="numeric"
                                            autoComplete={index === 0 ? 'one-time-code' : 'off'}
                                            autoFocus={index === 0}
                                            value={digit}
                                            readOnly={form.processing}
                                            onFocus={(event) => event.currentTarget.select()}
                                            onChange={(event) => enter(index, event.target.value)}
                                            onPaste={(event) => {
                                                event.preventDefault();
                                                enter(index, event.clipboardData.getData('text'));
                                            }}
                                            onKeyDown={(event) => {
                                                if (event.key === 'Backspace') {
                                                    event.preventDefault();
                                                    const previous = digit ? index : Math.max(0, index - 1);
                                                    enter(previous, '');
                                                    inputs.current[previous]?.focus();
                                                } else if (event.key === 'ArrowRight' || event.key === 'ArrowLeft') {
                                                    event.preventDefault();
                                                    inputs.current[
                                                        index + (event.key === 'ArrowLeft' ? -1 : 1)
                                                    ]?.focus();
                                                }
                                            }}
                                        />
                                    ))}
                                </div>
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
                        <Button size="lg" type="submit" loading={form.processing} loadingText="Verifying…">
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
                        <Button variant="default" size="lg" onClick={() => changeMode('recovery')}>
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
                                size="lg"
                                disabled={form.processing}
                                onClick={() => changeMode('another')}
                            >
                                Use another method
                            </Button>
                        )
                    )}
                    <Link
                        href="/login"
                        className="self-center rounded-sm px-2 py-2 text-xs text-fg-muted hover:text-fg hover:underline"
                    >
                        Back to sign in
                    </Link>
                </div>
            </div>
        </AuthFrame>
    );
}
