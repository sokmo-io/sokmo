import { useRef } from 'react';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { ActionBar } from '@/components/ActionBar';
import { useForm } from '@inertiajs/react';
import { AuthFrame } from '@/components/AuthFrame';
import { Button } from '@/components/Button';
import { Field, TextInput } from '@/components/Field';

export default function Owner() {
    const form = useForm({ name: '', email: '', team: 'Personal', password: '' });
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
                    form.post('/setup', { onError: focusError, onFinish: () => form.reset('password') });
                }}
            >
                <h1 className="text-display">Create the owner account</h1>
                {(
                    [
                        ['name', 'Your name'],
                        ['email', 'Email'],
                        ['team', 'Team name'],
                        ['password', 'Password (at least 12 characters)'],
                    ] as const
                ).map(([key, label]) => (
                    <Field key={key} label={label} error={form.errors[key]}>
                        {({ id, describedBy, invalid }) => (
                            <TextInput
                                id={id}
                                name={key}
                                aria-describedby={describedBy}
                                aria-invalid={invalid}
                                type={key === 'password' ? 'password' : key === 'email' ? 'email' : 'text'}
                                autoComplete={
                                    key === 'password' ? 'new-password' : key === 'team' ? 'organization' : key
                                }
                                value={form.data[key]}
                                onChange={(e) => form.setData(key, e.target.value)}
                                required
                            />
                        )}
                    </Field>
                ))}
                <ActionBar>
                    <Button type="submit" loading={form.processing}>
                        Create account
                    </Button>
                </ActionBar>
            </form>
        </AuthFrame>
    );
}
