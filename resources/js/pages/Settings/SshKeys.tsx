import { FormLayout, Context } from '@/layouts/FormLayout';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { ActionBar } from '@/components/ActionBar';
import { router, useForm } from '@inertiajs/react';
import { useRef, useState, type FormEvent } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Fact, Facts, SheetRow } from '@/components/Phone';
import { SshKeyFields } from '@/components/SshKeyFields';
import { useRoomy } from '@/hooks/useWide';
import { SettingsLayout } from '@/layouts/SettingsLayout';
import { Time } from '@/components/Time';
import { plural, pluralWord } from '@/lib/format';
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
    const roomy = useRoomy();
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
                    <Context icon="terminal" title="Site access" fold="A key here doesn’t grant server access">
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
                            {keys.map((key) =>
                                roomy ? (
                                    <li key={key.id} className="flex flex-wrap items-center gap-3 px-4 py-2.5">
                                        <div className="min-w-0 flex-[1_1_150px] max-lg:basis-full">
                                            <div className="text-[13px]">{key.name}</div>
                                            <div
                                                title={key.fingerprint}
                                                className="lg:truncate font-mono text-[11px] text-fg-muted"
                                            >
                                                {key.fingerprint}
                                            </div>
                                        </div>
                                        <span className="text-[12px] text-fg-muted">{plural(key.sites, 'site')}</span>
                                        <Time
                                            at={key.created_at}
                                            mode="date"
                                            prefix="added "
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
                                ) : (
                                    <li key={key.id}>
                                        <SheetRow
                                            title={key.name}
                                            end={plural(key.sites, 'site')}
                                            line={key.fingerprint}
                                        >
                                            {(close) => (
                                                <>
                                                    <Facts>
                                                        <Fact name="Fingerprint">
                                                            <span className="font-mono text-[12px]">
                                                                {key.fingerprint}
                                                            </span>
                                                        </Fact>
                                                        <Fact name="Works on">{plural(key.sites, 'site')}</Fact>
                                                        <Fact name="Added">
                                                            <Time at={key.created_at} mode="date" />
                                                        </Fact>
                                                    </Facts>
                                                    <div className="flex justify-end">
                                                        <Button
                                                            variant="danger"
                                                            onClick={() => {
                                                                close();
                                                                setRemoving(key);
                                                            }}
                                                        >
                                                            Remove
                                                        </Button>
                                                    </div>
                                                </>
                                            )}
                                        </SheetRow>
                                    </li>
                                ),
                            )}
                        </ul>
                    )}
                </Card>

                <Card as="section" aria-labelledby="add-key-title">
                    <CardHeader id="add-key-title" title="Add a key" icon="ssh-key" />
                    <form noValidate ref={formRef} onSubmit={submit} className="flex flex-col gap-3 px-4 pt-1 pb-4">
                        <SshKeyFields form={form} />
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
                            ? `Sokmo takes it off ${pluralWord(removing.sites, 'the', 'all')} ${plural(removing.sites, 'site')} it can log in to, and closes open sessions there. While a server does not answer, Sokmo keeps trying.`
                            : 'No site uses it yet.'
                    }
                >
                    <ActionBar cancel={() => setRemoving(null)} busy={busy} focusCancel>
                        <Button
                            variant="destructive"
                            loading={busy}
                            loadingText="Removing"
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
