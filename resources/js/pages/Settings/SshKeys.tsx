import { FormLayout, Context } from '@/layouts/FormLayout';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { ActionBar } from '@/components/ActionBar';
import { router, useForm } from '@inertiajs/react';
import { useRef, useState, type FormEvent } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Field, TextArea, TextInput } from '@/components/Field';
import { SettingsLayout } from '@/layouts/SettingsLayout';
import { Time } from '@/components/Time';
import type { SettingsSshKeysPageProps, SshKeyRow } from '@/types/pages';

export default function SettingsSshKeys({ keys }: SettingsSshKeysPageProps) {
    const form = useForm({ name: '', public_key: '' });
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);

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
        <SettingsLayout title="SSH keys">
            <FormLayout
                asideAt="2xl"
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
                        // The add form sits right below, so an empty list is one quiet line, not a picture.
                        <p className="border-t border-line px-4 py-3.5 text-[12.5px] text-fg-muted">
                            No keys yet. Add one below so an admin can grant you SSH access to a site.
                        </p>
                    ) : (
                        <ul className="divide-y divide-line-muted border-t border-line">
                            {keys.map((key) => (
                                <li key={key.id} className="flex flex-wrap items-center gap-3 px-4 py-2.5">
                                    <div className="min-w-0 flex-[1_1_150px] max-lg:basis-full">
                                        <div className="text-[13px]">{key.name}</div>
                                        <div className="lg:truncate font-mono text-[11px] text-fg-muted">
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
                                    <Button
                                        className="ml-auto"
                                        size="sm"
                                        variant="danger"
                                        onClick={() => setRemoving(key)}
                                    >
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
                                cancel={
                                    form.isDirty
                                        ? () => {
                                              form.reset();
                                              form.clearErrors();
                                          }
                                        : undefined
                                }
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
        </SettingsLayout>
    );
}
