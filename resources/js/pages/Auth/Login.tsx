import { ActionBar } from '@/components/ActionBar';
import { router, useForm, usePage } from '@inertiajs/react';
import { useEffect, useRef, type FormEvent } from 'react';

import { Button } from '@/components/Button';
import { Field, TextInput } from '@/components/Field';
import { Banner } from '@/components/FormAlert';
import { AuthFrame } from '@/components/AuthFrame';
import { PasskeyButton } from '@/components/PasskeyButton';
import { useFlash } from '@/hooks/useFlash';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import type { LoginPageProps } from '@/types/pages';

interface LoginForm {
    email: string;
    password: string;
}

export default function Login({ errors }: LoginPageProps) {
    useEffect(() => {
        const token = new URLSearchParams(location.hash.slice(1)).get('setup');
        if (!token) return;
        history.replaceState(history.state, '', location.pathname);
        router.post('/setup/link', { token }, { replace: true });
    }, []);
    const { success } = useFlash();
    const notice = usePage().props.status ?? success;

    const form = useForm<LoginForm>({ email: '', password: '' });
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

    return (
        <AuthFrame>
            <div className="flex flex-col gap-6">
                <div className="flex flex-col gap-1.5 text-center">
                    <h1 id="login-title" className="text-display">
                        Sign in to Sokmo
                    </h1>
                    <p className="text-[12.5px] text-fg-muted">Use the email and password of your account.</p>
                </div>

                {notice && (
                    <Banner tone={success ? 'info' : 'warning'} role="status">
                        {notice}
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
                            <TextInput
                                id={id}
                                type="password"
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
                    <ActionBar>
                        <Button type="submit" loading={form.processing} loadingText="Signing in…">
                            Sign in
                        </Button>
                    </ActionBar>
                </form>
                <PasskeyButton login disabled={form.processing} />
            </div>
        </AuthFrame>
    );
}
