import { ActionBar } from '@/components/ActionBar';
import { router, useForm } from '@inertiajs/react';
import { useEffect, useRef, useState, type FormEvent } from 'react';

import { Button } from '@/components/Button';
import { CantSignIn, quietLink } from '@/components/CantSignIn';
import { Checkbox } from '@/components/Checkbox';
import { Field, TextInput } from '@/components/Field';
import { PasswordInput } from '@/components/PasswordInput';
import { Banner } from '@/components/FormAlert';
import { AuthFrame } from '@/components/AuthFrame';
import { PasskeyButton } from '@/components/PasskeyButton';
import { useFlash } from '@/hooks/useFlash';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { cn } from '@/lib/cn';
import type { LoginPageProps } from '@/types/pages';

interface LoginForm {
    email: string;
    password: string;
    remember: boolean;
}

/** Empty for a link that was cut off, `null` without one. */
const setupToken = () =>
    typeof location === 'undefined' ? null : new URLSearchParams(location.hash.slice(1)).get('setup');

export default function Login({ errors }: LoginPageProps) {
    // While a setup link opens, the page asks for no passkey: that answer could bring the old session back.
    const [opening, setOpening] = useState(() => setupToken() !== null);
    useEffect(() => {
        function open() {
            const token = setupToken();
            if (token === null) return;
            history.replaceState(history.state, '', location.pathname);
            setOpening(true);
            router.post(
                '/setup/link',
                { token },
                // Another link that opens meanwhile interrupts this one and goes on.
                { replace: true, onFinish: ({ interrupted }) => setOpening(interrupted) },
            );
        }
        open();
        window.addEventListener('hashchange', open);
        return () => window.removeEventListener('hashchange', open);
    }, []);
    const { success } = useFlash();
    const [locked, setLocked] = useState(false);

    const form = useForm<LoginForm>({ email: '', password: '', remember: false });
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        const missing = {
            ...(!form.data.email.trim()
                ? { email: 'Enter the email you sign in with.' }
                : event.currentTarget.querySelector<HTMLInputElement>('[name=email]')?.validity.typeMismatch
                  ? { email: 'Enter a valid email address.' }
                  : {}),
            ...(form.data.password ? {} : { password: 'Enter your password.' }),
        };
        if (Object.keys(missing).length > 0) {
            form.clearErrors();
            form.setError(missing);
            focusError();
            return;
        }
        form.post('/login', { onFinish: () => form.reset('password'), onError: focusError });
    }

    const emailError = form.errors.email ?? errors?.email;
    const passwordError = form.errors.password ?? errors?.password;

    if (locked) {
        return (
            <AuthFrame>
                <CantSignIn email={form.data.email} onBack={() => setLocked(false)} />
            </AuthFrame>
        );
    }
    return (
        <AuthFrame>
            <div className="flex flex-col gap-6">
                <div className="flex flex-col gap-1.5 text-center">
                    <h1 id="login-title" className="text-display">
                        Sign in to Sokmo
                    </h1>
                    <p className="text-[12.5px] text-fg-muted">Use the email and password of your account.</p>
                </div>

                {success && (
                    <Banner tone="info" role="status">
                        {success}
                    </Banner>
                )}

                <form
                    ref={formRef}
                    onSubmit={submit}
                    aria-labelledby="login-title"
                    className="flex flex-col gap-4"
                    noValidate
                >
                    <Field label="Email" error={emailError}>
                        {({ id, describedBy, invalid }) => (
                            <TextInput
                                id={id}
                                type="email"
                                name="email"
                                aria-describedby={describedBy}
                                aria-invalid={invalid}
                                value={form.data.email}
                                onChange={(event) => form.setData('email', event.target.value)}
                                autoComplete="username webauthn"
                                autoCapitalize="none"
                                spellCheck={false}
                                required
                            />
                        )}
                    </Field>
                    <Field label="Password" error={passwordError}>
                        {({ id, describedBy, invalid }) => (
                            <PasswordInput
                                id={id}
                                name="password"
                                aria-describedby={describedBy}
                                aria-invalid={invalid}
                                value={form.data.password}
                                onChange={(event) => form.setData('password', event.target.value)}
                                autoComplete="current-password"
                                required
                            />
                        )}
                    </Field>
                    <label className="-my-1 flex min-h-8 cursor-pointer items-center gap-2.5 self-start text-[12.5px] pointer-coarse:min-h-11">
                        <Checkbox
                            name="remember"
                            checked={form.data.remember}
                            onCheckedChange={(checked) => form.setData('remember', checked)}
                        />
                        Stay signed in for 30 days
                    </label>
                    <ActionBar>
                        <Button type="submit" loading={form.processing} loadingText="Signing in">
                            Sign in
                        </Button>
                    </ActionBar>
                </form>
                <div className="flex flex-col gap-3">
                    <PasskeyButton login remember={form.data.remember} disabled={form.processing || opening} />
                    <button
                        type="button"
                        className={cn(quietLink, '-mb-2 self-center')}
                        onClick={() => setLocked(true)}
                    >
                        Can’t sign in?
                    </button>
                </div>
            </div>
        </AuthFrame>
    );
}
