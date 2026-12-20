import { EmptyState } from '@/components/EmptyState';
import { FormLayout, Context } from '@/layouts/FormLayout';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { ActionBar } from '@/components/ActionBar';
import { router, useForm } from '@inertiajs/react';
import { useRef, useState, type FormEvent } from 'react';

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
    const formRef = useRef<HTMLFormElement>(null);
    const nameRef = useRef<HTMLInputElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);

    const focusName = () => {
        nameRef.current?.scrollIntoView({ block: 'center' });
        nameRef.current?.focus({ preventScroll: true });
    };

    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.post('/settings/ssh-keys', { onError: focusError, preserveScroll: true, onSuccess: () => form.reset() });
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
            <PageHeader crumbs={[{ label: 'Settings' }, { label: 'SSH keys' }]} title="SSH keys" />
            <SettingsNav />
            <FormLayout
                aside={
                    <Context icon="terminal" title="Site access">
                        <p>
                            Adding a key here doesn’t grant server access. An owner or admin grants it under the site’s
                            SSH access settings.
                        </p>
                        <p>Share only the public key from the .pub file. Keep your private key on your device.</p>
                    </Context>
                }
            >
                <Card as="section" aria-labelledby="keys-title">
                    <CardHeader id="keys-title" title="Your keys" icon="ssh-key" description={`${keys.length} of 20`} />
                    {keys.length === 0 ? (
                        <EmptyState
                            bare
                            art="keys"
                            title="No SSH keys"
                            level="h3"
                            action={
                                <Button
                                    size="sm"
                                    variant="invisible"
                                    className="underline underline-offset-4"
                                    onClick={focusName}
                                >
                                    Add a key
                                </Button>
                            }
                        >
                            Save a public key so an admin can grant you SSH access to a site.
                        </EmptyState>
                    ) : (
                        <ul className="divide-y divide-line-muted border-t border-line">
                            {keys.map((key) => (
                                <li key={key.id} className="flex flex-wrap items-center gap-3 px-4 py-2.5">
                                    <div className="min-w-0 flex-[1_1_150px]">
                                        <div className="text-[13px]">{key.name}</div>
                                        <div className="truncate font-mono text-[11px] text-fg-muted">
                                            {key.fingerprint}
                                        </div>
                                    </div>
                                    <span className="text-[12px] text-fg-muted">
                                        {key.sites === 1 ? '1 site' : `${key.sites} sites`}
                                    </span>
                                    <Time
                                        at={key.created_at}
                                        mode="date"
                                        className="font-mono text-[11px] text-fg-muted"
                                    />
                                    <Button size="sm" variant="danger" onClick={() => setRemoving(key)}>
                                        Remove
                                    </Button>
                                </li>
                            ))}
                        </ul>
                    )}
                </Card>

                <Card as="section" aria-labelledby="add-key-title">
                    <CardHeader id="add-key-title" title="Add a key" icon="ssh-key" />
                    <form noValidate ref={formRef} onSubmit={submit} className="flex flex-col gap-3 px-4 pt-1 pb-4">
                        <Field label="Name" hint="Where the key lives, such as MacBook or CI." error={form.errors.name}>
                            {({ id, describedBy, invalid }) => (
                                <TextInput
                                    ref={nameRef}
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
                                    Run <code className="font-mono text-fg-2">cat ~/.ssh/id_ed25519.pub</code> and paste
                                    the line. No key yet?{' '}
                                    <code className="font-mono text-fg-2">ssh-keygen -t ed25519</code> makes one.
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
                                    placeholder="ssh-ed25519 AAAA... you@laptop"
                                    spellCheck={false}
                                    required
                                />
                            )}
                        </Field>
                        <div>
                            <ActionBar
                                cancel={() => {
                                    form.reset();
                                    form.clearErrors();
                                }}
                                busy={form.processing}
                            >
                                <Button type="submit" variant="primary" loading={form.processing}>
                                    Add key
                                </Button>
                            </ActionBar>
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
                    <ActionBar cancel={() => setRemoving(null)} busy={busy} focusCancel>
                        <Button
                            variant="destructive"
                            loading={busy}
                            loadingText="Removing…"
                            onClick={() => removing && remove(removing)}
                        >
                            Remove key
                        </Button>
                    </ActionBar>
                </Dialog>
            </FormLayout>
        </>
    );
}
