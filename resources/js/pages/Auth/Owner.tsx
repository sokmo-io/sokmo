import { useForm } from '@inertiajs/react';
import { AuthFrame } from '@/components/AuthFrame';
import { Button } from '@/components/Button';
import { Field, TextInput } from '@/components/Field';

export default function Owner() {
    const form = useForm({ name: '', email: '', team: 'Personal', password: '' });
    return (
        <AuthFrame>
            <form
                className="flex flex-col gap-4"
                onSubmit={(event) => {
                    event.preventDefault();
                    form.post('/setup', { onFinish: () => form.reset('password') });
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
                <Button type="submit" loading={form.processing}>
                    Create account
                </Button>
            </form>
        </AuthFrame>
    );
}
