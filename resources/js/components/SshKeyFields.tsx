import type { InertiaFormProps } from '@inertiajs/react';
import { Field, TextArea, TextInput } from '@/components/Field';

type KeyForm = InertiaFormProps<{ name: string; public_key: string }>;

export function SshKeyFields({ form }: { form: KeyForm }) {
    return (
        <>
            <Field label="Name" hint="Where the key lives, such as MacBook or CI." error={form.errors.name}>
                {({ id, describedBy, invalid }) => (
                    <TextInput
                        id={id}
                        aria-describedby={describedBy}
                        aria-invalid={invalid}
                        value={form.data.name}
                        onChange={(event) => form.setData('name', event.target.value)}
                        maxLength={100}
                        required
                    />
                )}
            </Field>
            <Field
                label="Public key"
                hint={
                    <>
                        Run <code className="font-mono text-fg-2">cat ~/.ssh/id_ed25519.pub</code> and paste the line.
                        No key yet? <code className="font-mono whitespace-nowrap text-fg-2">ssh-keygen -t ed25519</code>{' '}
                        makes one.
                    </>
                }
                error={form.errors.public_key}
            >
                {({ id, describedBy, invalid }) => (
                    <TextArea
                        id={id}
                        aria-describedby={describedBy}
                        aria-invalid={invalid}
                        value={form.data.public_key}
                        onChange={(event) => form.setData('public_key', event.target.value)}
                        placeholder="ssh-ed25519 AAAA… you@laptop"
                        spellCheck={false}
                        required
                    />
                )}
            </Field>
        </>
    );
}
