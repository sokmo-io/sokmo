import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { Trash } from '@/components/icons';
import { ActionBar } from '@/components/ActionBar';
import { router, useForm } from '@inertiajs/react';
import { useRef, useState, type FormEvent } from 'react';

import { CopyButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card, CardHeader, CardBody } from '@/components/Card';
import { CommandText } from '@/components/CommandBox';
import { Dialog } from '@/components/Dialog';
import { Field } from '@/components/Field';
import { Banner } from '@/components/FormAlert';
import type { SshAccess, SshKeyOption } from '@/types/pages';
import { Picker } from '@/components/Picker';
import { HowThisWorks, SheetActions, SettingRow } from '@/components/PhoneRows';
import { useRoomy } from '@/hooks/useWide';

/** The site's developer SSH access: who may log in as its Unix user, and how. */
export function SshAccessCard({
    siteId,
    access,
    canManage,
}: {
    siteId: string;
    access: SshAccess;
    canManage: boolean;
}) {
    const form = useForm({ ssh_key: access.available[0]?.id ?? '' });
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const shared = access.shared_sites.join(', ');
    const port = access.port === 22 ? '' : ` -p ${access.port}`;
    const command = `ssh${port} ${access.user}@${access.host}`;

    const rows = !useRoomy();
    const grant = (event: FormEvent, done?: () => void) => {
        event.preventDefault();
        form.post(`/sites/${siteId}/ssh-keys`, { onError: focusError, onSuccess: done, preserveScroll: true });
    };
    const [revoking, setRevoking] = useState<SshKeyOption | null>(null);
    const [busy, setBusy] = useState(false);
    const revoke = (key: SshKeyOption) =>
        router.delete(`/sites/${siteId}/ssh-keys/${key.id}`, {
            preserveScroll: true,
            onStart: () => setBusy(true),
            onFinish: () => {
                setBusy(false);
                setRevoking(null);
            },
        });

    const explains = (
        <p className="max-w-2xl text-[12.5px] leading-relaxed text-fg-muted">
            People with a granted key can log in as <code>{access.user}</code> to read logs, run commands and look at
            files. They cannot use sudo.{' '}
            {shared && <strong className="text-fg">This key also gives access to {shared}. </strong>}
            Keys come from each person&rsquo;s Settings → SSH keys.
        </p>
    );
    const grantForm = (done?: () => void) => (
        <form
            noValidate
            ref={formRef}
            onSubmit={(event) => grant(event, done)}
            className="flex flex-wrap items-end gap-2"
        >
            <Field label="Grant a key" error={form.errors.ssh_key} className="min-w-0 w-full">
                {({ id, describedBy, invalid }) => (
                    <Picker
                        label="Grant a key"
                        id={id}
                        describedBy={describedBy}
                        invalid={invalid}
                        value={form.data.ssh_key}
                        searchPlaceholder="Find a key"
                        options={access.available.map((key) => ({
                            value: key.id,
                            label: `${key.name} (${key.owner})`,
                            hint: key.fingerprint,
                        }))}
                        onChange={(key) => form.setData('ssh_key', key)}
                    />
                )}
            </Field>
            <ActionBar
                cancel={
                    form.isDirty && !done
                        ? () => {
                              form.reset();
                              form.clearErrors();
                          }
                        : undefined
                }
                busy={form.processing}
            >
                <Button type="submit" loading={form.processing}>
                    Grant access
                </Button>
            </ActionBar>
        </form>
    );

    return (
        <Card as="section" aria-labelledby="ssh-access-title">
            <CardHeader
                id="ssh-access-title"
                title="SSH access"
                icon="ssh-key"
                description={`log in as ${access.user}`}
            />
            <CardBody className="flex flex-col gap-3">
                {access.pending && (
                    <Banner tone="warning" title="The server does not have the latest change yet">
                        Sokmo retries every five minutes until it does
                        {access.error ? `. Last attempt: ${access.error}` : '.'}
                    </Banner>
                )}
                {!access.pending && access.error && (
                    <Banner tone="warning" title="The server may have another list of keys">
                        {access.error} When you add or remove a key here, Sokmo sends the whole list again.
                    </Banner>
                )}
                {!access.agent ? (
                    <Banner tone="info">
                        Developer keys need the server to run through the Sokmo agent. Use{' '}
                        <strong>Switch to the Sokmo agent</strong> first, under Access on the server page.
                    </Banner>
                ) : rows ? (
                    <HowThisWorks>{explains}</HowThisWorks>
                ) : (
                    explains
                )}

                {access.keys.length > 0 && (
                    <>
                        <div className="flex max-lg:flex-wrap max-lg:justify-end items-center gap-2 font-mono text-[12px]">
                            <code className="lg:truncate max-lg:w-full">
                                <CommandText value={command} />
                            </code>
                            <CopyButton value={command} label="Copy SSH command" />
                        </div>
                        <ul className="divide-y divide-border rounded-md border border-border max-sm:-mx-4 max-sm:rounded-none max-sm:border-x-0">
                            {rows &&
                                access.keys.map((key) => (
                                    <li key={key.id}>
                                        <SettingRow name={key.name} note={key.owner} about={key.owner}>
                                            {(close) => (
                                                <>
                                                    <code className="text-[12px] text-fg-muted [overflow-wrap:anywhere]">
                                                        {key.fingerprint}
                                                    </code>
                                                    {!key.direct && <p>Granted on {key.via.join(', ')}</p>}
                                                    {canManage && key.direct && (
                                                        <SheetActions
                                                            items={[
                                                                {
                                                                    label: 'Remove',
                                                                    icon: Trash,
                                                                    danger: true,
                                                                    onSelect: () => {
                                                                        close();
                                                                        setRevoking(key);
                                                                    },
                                                                },
                                                            ]}
                                                        />
                                                    )}
                                                </>
                                            )}
                                        </SettingRow>
                                    </li>
                                ))}
                            {!rows &&
                                access.keys.map((key) => (
                                    <li
                                        key={key.id}
                                        className="flex max-lg:flex-col max-lg:items-end max-lg:*:first:w-full items-center gap-3 px-3 py-2"
                                    >
                                        <div className="min-w-0 flex-1">
                                            <div className="text-[13px]">
                                                {key.name} <span className="text-fg-muted">· {key.owner}</span>
                                            </div>
                                            <div
                                                title={key.fingerprint}
                                                className="lg:truncate font-mono text-[11px] text-fg-muted"
                                            >
                                                {key.fingerprint}
                                            </div>
                                        </div>
                                        {!key.direct && (
                                            <span className="max-w-1/2 text-xs text-fg-muted [overflow-wrap:anywhere]">
                                                Granted on {key.via.join(', ')}
                                            </span>
                                        )}
                                        {canManage && key.direct && (
                                            <Button size="sm" variant="danger" onClick={() => setRevoking(key)}>
                                                Remove
                                            </Button>
                                        )}
                                    </li>
                                ))}
                        </ul>
                    </>
                )}

                {canManage &&
                    access.agent &&
                    (access.available.length > 0 ? (
                        rows ? (
                            <div className="-mx-4 -mb-4 border-t border-line-muted">
                                <SettingRow name="Grant a key" about="The key can log in to this site.">
                                    {(close) => grantForm(close)}
                                </SettingRow>
                            </div>
                        ) : (
                            grantForm()
                        )
                    ) : (
                        <p className="text-[12.5px] text-fg-muted">
                            No other keys in this team. Team members add theirs in Settings → SSH keys.
                        </p>
                    ))}
            </CardBody>
            <Dialog
                open={revoking !== null}
                onClose={() => setRevoking(null)}
                locked={busy}
                icon="ssh-key"
                title={`Remove ${revoking?.name ?? 'this key'} from this site?`}
                description={
                    revoking?.via.length
                        ? 'This key will still work here and on other sites using this user. It is also granted on ' +
                          revoking.via.join(', ') +
                          '.'
                        : 'This key will stop working here' +
                          (shared ? ' and on ' + shared : '') +
                          '. All open SSH sessions as ' +
                          access.user +
                          ' will close.'
                }
            >
                <ActionBar cancel={() => setRevoking(null)} busy={busy} focusCancel>
                    <Button
                        variant="destructive"
                        loading={busy}
                        loadingText="Removing"
                        onClick={() => revoking && revoke(revoking)}
                    >
                        {revoking?.via.length ? 'Remove grant' : 'Remove access'}
                    </Button>
                </ActionBar>
            </Dialog>
        </Card>
    );
}
