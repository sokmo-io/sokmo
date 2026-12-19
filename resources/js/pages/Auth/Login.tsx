import { useForm, usePage } from '@inertiajs/react';
import { useRef, useState, type FormEvent } from 'react';

import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { Field, TextInput } from '@/components/Field';
import { Banner } from '@/components/FormAlert';
import { OyenHead } from '@/components/OyenHead';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import type { LoginPageProps } from '@/types/pages';

interface LoginForm {
    email: string;
    password: string;
}

export default function Login({ errors }: LoginPageProps) {
    const notice = usePage().props.status ?? null;
    const [peeking, setPeeking] = useState(false);
    const form = useForm<LoginForm>({ email: '', password: '' });
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        const missing = {
            ...(form.data.email.trim() ? {} : { email: 'Enter the email you sign in with.' }),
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
    const hasError = Boolean(emailError || passwordError);

    return (
        <main className="flex min-h-dvh flex-col items-center bg-subtle px-4 pt-[12vh] pb-10 text-fg">
            <div className="flex w-full max-w-[340px] flex-col items-center gap-5">
                <OyenHead size={44} eyesClosed={peeking} alert={hasError} sleepAfter={20000} />
                <h1 id="login-title" className="text-center text-2xl font-light tracking-[-0.01em]">
                    Sign in to sokmo
                </h1>

                {notice && (
                    <Banner tone="warning" role="status" className="w-full">
                        {notice}
                    </Banner>
                )}

                <Card as="section" aria-labelledby="login-title" className="w-full p-4 shadow-xs">
                    <form ref={formRef} onSubmit={submit} className="flex flex-col gap-4" noValidate>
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
                                    autoComplete="username"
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
                                    onFocus={() => setPeeking(true)}
                                    onBlur={() => setPeeking(false)}
                                    autoComplete="current-password"
                                    required
                                />
                            )}
                        </Field>
                        <Button
                            type="submit"
                            loading={form.processing}
                            loadingText="Signing in…"
                            className="mt-1 w-full"
                        >
                            Sign in
                        </Button>
                    </form>
                </Card>
                <p className="text-center text-xs text-fg-muted">
                    <span lang="ms">Oyen jaga server kau.</span> Oyen guards your servers.
                </p>
            </div>
        </main>
    );
}
