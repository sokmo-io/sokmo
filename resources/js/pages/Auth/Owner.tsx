import { useRef } from 'react';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { ActionBar } from '@/components/ActionBar';
import { useForm } from '@inertiajs/react';
import { AuthFrame } from '@/components/AuthFrame';
import { Button } from '@/components/Button';
import { Field, TextInput } from '@/components/Field';
import { PasswordInput } from '@/components/PasswordInput';

export default function Owner() {
    const form = useForm({ name: '', email: '', team: 'Personal', password: '', password_confirmation: '' });
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    return (
        <AuthFrame>
            <form
                noValidate
                ref={formRef}
                className="flex flex-col gap-4"
                onSubmit={(event) => {
                    event.preventDefault();
                    form.post('/setup', {
                        onError: focusError,
                        onFinish: () => form.reset('password', 'password_confirmation'),
                    });
                }}
            >
                <div className="flex flex-col gap-1.5">
                    <h1 className="text-display">Create the owner account</h1>
                    <p className="text-ui text-fg-muted">
                        Only the private link from your server opens this page, so nobody else can take the panel.
                    </p>
                </div>
                {(
                    [
                        ['name', 'Your name', 'name'],
                        // What a password manager saves the password for.
                        ['email', 'Email', 'username'],
                        ['team', 'Team name', 'organization'],
                    ] as const
                ).map(([key, label, autoComplete]) => (
                    <Field key={key} label={label} error={form.errors[key]}>
                        {({ id, describedBy, invalid }) => (
                            <TextInput
                                id={id}
                                name={key}
                                aria-describedby={describedBy}
                                aria-invalid={invalid}
                                type={key === 'email' ? 'email' : 'text'}
                                autoComplete={autoComplete}
                                value={form.data[key]}
                                onChange={(e) => form.setData(key, e.target.value)}
                                required
                            />
                        )}
                    </Field>
                ))}
                <Field label="Password (at least 12 characters)" error={form.errors.password}>
                    {({ id, describedBy, invalid }) => (
                        <PasswordInput
                            id={id}
                            name="password"
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            value={form.data.password}
                            onChange={(event) => form.setData('password', event.target.value)}
                            autoComplete="new-password"
                            required
                        />
                    )}
                </Field>
                <Field label="Confirm password">
                    {({ id }) => (
                        <PasswordInput
                            id={id}
                            name="password_confirmation"
                            what="confirmed password"
                            value={form.data.password_confirmation}
                            onChange={(event) => form.setData('password_confirmation', event.target.value)}
                            autoComplete="new-password"
                            required
                        />
                    )}
                </Field>
                <ActionBar>
                    <Button type="submit" loading={form.processing}>
                        Create account
                    </Button>
                </ActionBar>
            </form>
        </AuthFrame>
    );
}
