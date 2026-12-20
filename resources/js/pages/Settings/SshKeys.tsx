import { router, useForm } from '@inertiajs/react';
import { useState, type FormEvent } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Field, TextArea, TextInput } from '@/components/Field';
import { PageHeader } from '@/components/PageHeader';
import { SettingsNav } from '@/components/SettingsNav';
import { Time } from '@/components/Time';
import type { SettingsSshKeysPageProps, SshKeyRow } from '@/types/pages';

export default function SettingsSshKeys({ keys }: SettingsSshKeysPageProps) {
    const form = useForm({ name: '', public_key: '' });

    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.post('/settings/ssh-keys', { preserveScroll: true, onSuccess: () => form.reset() });
    };
    const [removing, setRemoving] = useState<SshKeyRow | null>(null);
    const [busy, setBusy] = useState(false);
    const remove = (key: SshKeyRow) =>
        router.delete(`/settings/ssh-keys/${key.id}`, {
            preserveScroll: true,
            onStart: () => setBusy(true),
            onFinish: () => {
                setBusy(false);
                setRemoving(null);
            },
        });

    return (
        <>
            <PageHeader
                crumbs={[{ label: 'Settings' }, { label: 'SSH keys' }]}
                title="SSH keys"
                description="Your public keys. An owner or admin grants a key a site; then you can log in as that site's own user to read logs and run commands."
            />
            <SettingsNav />

            <Card as="section" aria-labelledby="keys-title">
                <CardHeader id="keys-title" title="Your keys" icon="ssh-key" description={`${keys.length} of 20`} />
                {keys.length === 0 ? (
                    <p className="px-4 pt-1 pb-4 text-[12.5px] text-fg-muted">
                        No keys yet. Add the public half of your key below: the contents of a .pub file, never the
                        private key.
                    </p>
                ) : (
                    <ul className="divide-y divide-border border-t border-border">
                        {keys.map((key) => (
                            <li key={key.id} className="flex items-center gap-3 px-4 py-2.5">
                                <div className="min-w-0 flex-1">
                                    <div className="text-[13px]">{key.name}</div>
                                    <div className="truncate font-mono text-[11px] text-fg-muted">
                                        {key.fingerprint}
                                    </div>
                                </div>
                                <span className="text-[12px] text-fg-muted">
                                    {key.sites === 1 ? '1 site' : `${key.sites} sites`}
                                </span>
                                <Time at={key.created_at} mode="date" className="font-mono text-[11px] text-fg-muted" />
                                <Button size="sm" variant="danger" onClick={() => setRemoving(key)}>
                                    Remove
                                </Button>
                            </li>
                        ))}
                    </ul>
                )}
            </Card>

            <Card as="section" aria-labelledby="add-key-title" className="mt-3.5">
                <CardHeader id="add-key-title" title="Add a key" icon="ssh-key" />
                <form onSubmit={submit} className="flex flex-col gap-3 px-4 pt-1 pb-4">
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
                        hint="Run cat ~/.ssh/id_ed25519.pub and paste the line. No key yet? ssh-keygen -t ed25519 makes one."
                        error={form.errors.public_key}
                    >
                        {({ id, describedBy, invalid }) => (
                            <TextArea
                                id={id}
                                aria-describedby={describedBy}
                                aria-invalid={invalid}
                                value={form.data.public_key}
                                onChange={(event) => form.setData('public_key', event.target.value)}
                                placeholder="ssh-ed25519 AAAA... you@laptop"
                                spellCheck={false}
                                required
                            />
                        )}
                    </Field>
                    <div>
                        <Button type="submit" variant="primary" loading={form.processing}>
                            Add key
                        </Button>
                    </div>
                </form>
            </Card>
            <Dialog
                open={removing !== null}
                onClose={() => setRemoving(null)}
                locked={busy}
                icon="ssh-key"
                title={`Remove ${removing?.name ?? 'this key'}?`}
                description={
                    removing && removing.sites > 0
                        ? `It stops working on ${removing.sites === 1 ? 'the 1 site' : `all ${removing.sites} sites`} it can log in to at once, and open sessions there are closed.`
                        : 'No site uses it yet.'
                }
            >
                <div className="flex justify-end gap-2">
                    <Button onClick={() => setRemoving(null)} disabled={busy}>
                        Keep it
                    </Button>
                    <Button
                        variant="danger"
                        loading={busy}
                        loadingText="Removing…"
                        onClick={() => removing && remove(removing)}
                        data-autofocus
                    >
                        Remove key
                    </Button>
                </div>
            </Dialog>
        </>
    );
}
