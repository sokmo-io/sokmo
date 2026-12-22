import { router, useForm } from '@inertiajs/react';
import { useRef, useState, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { Field, TextInput } from '@/components/Field';
import { Banner, FormAlert } from '@/components/FormAlert';
import { Icon } from '@/components/Icon';
import { Menu } from '@/components/Menu';
import { StatusChip } from '@/components/SettingsNav';
import { Spinner } from '@/components/Spinner';
import { Time } from '@/components/Time';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { Context, FormLayout } from '@/layouts/FormLayout';
import { SettingsLayout } from '@/layouts/SettingsLayout';
import { cn } from '@/lib/cn';
import { plural } from '@/lib/format';
import { compact } from '@/lib/validate';
import type { StorageConnection } from '@/types/models';
import type { SettingsStoragePageProps } from '@/types/pages';

const BASE = '/settings/storage';

export default function SettingsStorage({ connections, can_manage }: SettingsStoragePageProps) {
    const [editing, setEditing] = useState<StorageConnection | 'new' | null>(null);

    return (
        <SettingsLayout
            title="Storage"
            description="Connect S3-compatible buckets once, then use them on any site of this team."
        >
            <FormLayout
                asideAt="2xl"
                aside={
                    <Context icon="backup" title="Keys and access">
                        <p>
                            Make a key that reaches only this bucket, and may read, write and delete there. Keys are
                            encrypted, and the secret is never shown again.
                        </p>
                        <p>
                            To use a bucket on a site, open the site’s Environment tab and choose Use storage. Sokmo
                            writes the keys to its .env.
                        </p>
                    </Context>
                }
            >
                {!can_manage && (
                    <Banner tone="info" title="Read only">
                        Only owners and admins of this team can add, change, test or remove connections.
                    </Banner>
                )}

                <section aria-labelledby="connections-title" className="flex min-w-0 flex-col">
                    {connections.length === 0 ? (
                        <>
                            <h2 id="connections-title" className="sr-only">
                                Connections
                            </h2>
                            <EmptyState
                                art="storage"
                                title="No storage connected"
                                level="h3"
                                action={
                                    can_manage && (
                                        <EmptyStateAction onClick={() => setEditing('new')}>
                                            Connect a bucket
                                        </EmptyStateAction>
                                    )
                                }
                            >
                                {can_manage
                                    ? 'You need the endpoint, a bucket and a key from any S3-compatible service.'
                                    : 'Ask an owner or admin to connect a bucket.'}
                            </EmptyState>
                        </>
                    ) : (
                        <Card>
                            <CardHeader
                                id="connections-title"
                                title="Connections"
                                icon="backup"
                                description={plural(connections.length, 'bucket')}
                                actions={
                                    can_manage && (
                                        <Button size="sm" icon="backup" onClick={() => setEditing('new')}>
                                            Connect a bucket
                                        </Button>
                                    )
                                }
                            />
                            <ul className="flex flex-col px-2 pb-2">
                                {connections.map((connection) => (
                                    <ConnectionRow
                                        key={connection.id}
                                        connection={connection}
                                        canManage={can_manage}
                                        onEdit={() => setEditing(connection)}
                                    />
                                ))}
                            </ul>
                        </Card>
                    )}
                </section>

                {can_manage && <ConnectionDialog editing={editing} onClose={() => setEditing(null)} />}
            </FormLayout>
        </SettingsLayout>
    );
}

function ConnectionRow({
    connection,
    canManage,
    onEdit,
}: {
    connection: StorageConnection;
    canManage: boolean;
    onEdit: () => void;
}) {
    const [busy, setBusy] = useState<'test' | 'remove' | null>(null);
    const [removing, setRemoving] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const failed = Boolean(connection.test_error);

    function options(kind: 'test' | 'remove') {
        return {
            preserveScroll: true,
            onStart: () => {
                setBusy(kind);
                setError(null);
            },
            onError: (errors: Record<string, string>) =>
                setError(Object.values(errors)[0] ?? 'That didn’t work. Try again.'),
            onFinish: () => {
                setBusy(null);
                setRemoving(false);
            },
        };
    }

    return (
        <li
            aria-labelledby={`storage-${connection.id}`}
            className="ui-lift relative flex flex-col gap-2.5 rounded-md px-2 py-3 hover:bg-hover [&+&]:before:absolute [&+&]:before:inset-x-2 [&+&]:before:top-0 [&+&]:before:h-px [&+&]:before:bg-line"
        >
            <div className="flex flex-wrap items-start gap-x-3 gap-y-3">
                <span
                    aria-hidden="true"
                    className={cn(
                        'grid size-7 shrink-0 place-items-center rounded-md border',
                        failed
                            ? 'border-transparent bg-danger-muted text-danger-fg'
                            : 'border-line bg-raised text-fg-2',
                    )}
                >
                    <Icon name="backup" size={14} />
                </span>
                <div className="flex min-w-0 flex-[1_1_240px] flex-col gap-[3px]">
                    <h3
                        id={`storage-${connection.id}`}
                        className="min-w-0 text-[12.5px] font-semibold [overflow-wrap:anywhere]"
                    >
                        {connection.name}
                    </h3>
                    <span className="font-mono text-[11px] text-fg-2 [overflow-wrap:anywhere]">
                        {connection.bucket}
                        {connection.prefix && `/${connection.prefix}`}
                    </span>
                    <span className="font-mono text-[11px] text-fg-subtle [overflow-wrap:anywhere]">
                        {connection.endpoint} · {connection.region}
                        {connection.key_hint && (
                            <>
                                {' · '}
                                <span className="whitespace-nowrap">key {connection.key_hint}</span>
                            </>
                        )}
                    </span>
                </div>
                {canManage && (
                    <div className="ml-auto flex items-center justify-end gap-2">
                        <Menu
                            label={`More actions for ${connection.name}`}
                            items={[
                                { label: 'Edit', onSelect: onEdit, disabled: busy !== null },
                                {
                                    label: 'Remove',
                                    onSelect: () => setRemoving(true),
                                    danger: true,
                                    disabled: busy !== null,
                                },
                            ]}
                        />
                        <Button
                            size="sm"
                            onClick={() => router.post(`${BASE}/${connection.id}/test`, {}, options('test'))}
                            loading={busy === 'test'}
                            loadingText="Testing…"
                            disabled={busy === 'remove'}
                        >
                            Test connection
                        </Button>
                    </div>
                )}
            </div>

            <div aria-live="polite" className="flex flex-col gap-1 sm:pl-10">
                {busy === 'test' ? (
                    <p className="flex min-h-[22px] items-center gap-2 text-[12px] text-info-fg">
                        <Spinner size={14} /> Writing, reading and deleting a small file…
                    </p>
                ) : (
                    <p className="flex min-h-[22px] flex-wrap items-center gap-x-2 gap-y-1 font-mono text-[11px] text-fg-subtle">
                        <StatusChip tone={!connection.tested_at ? 'muted' : failed ? 'bad' : 'ok'}>
                            {!connection.tested_at ? 'not tested' : failed ? 'failed' : 'works'}
                        </StatusChip>
                        {connection.tested_at && <Time at={connection.tested_at} />}
                    </p>
                )}
                {failed && busy !== 'test' && (
                    <p className="text-[12px] leading-normal text-danger-fg [overflow-wrap:anywhere]">
                        {connection.test_error}
                    </p>
                )}
            </div>

            <FormAlert messages={[error]} className="sm:ml-10" />

            {canManage && (
                <Dialog
                    open={removing}
                    onClose={() => setRemoving(false)}
                    locked={busy !== null}
                    title={`Remove ${connection.name}?`}
                    description="Files in the bucket stay. Sites that use it keep working, because the keys are in their own .env. To end their access, delete the key at your storage service."
                >
                    <ActionBar cancel={() => setRemoving(false)} busy={busy !== null} focusCancel>
                        <Button
                            variant="destructive"
                            loading={busy === 'remove'}
                            loadingText="Removing…"
                            onClick={() => router.delete(`${BASE}/${connection.id}`, options('remove'))}
                        >
                            Remove connection
                        </Button>
                    </ActionBar>
                </Dialog>
            )}
        </li>
    );
}

function ConnectionDialog({ editing, onClose }: { editing: StorageConnection | 'new' | null; onClose: () => void }) {
    const [busy, setBusy] = useState(false);
    // The form stays while the sheet slides away.
    const [shown, setShown] = useState(editing);
    if (editing && editing !== shown) {
        setShown(editing);
    }
    const connection = shown === 'new' ? null : shown;

    return (
        <Dialog
            open={editing !== null}
            onClose={onClose}
            locked={busy}
            className="w-[min(560px,calc(100vw-2rem))]"
            title={connection ? `Edit ${connection.name}` : 'Connect a bucket'}
            description="After saving, Sokmo writes, reads and deletes one small file to test it."
        >
            <ConnectionForm key={connection?.id ?? 'new'} connection={connection} onClose={onClose} onBusy={setBusy} />
        </Dialog>
    );
}

interface StorageForm {
    name: string;
    endpoint: string;
    region: string;
    bucket: string;
    prefix: string;
    access_key: string;
    secret_key: string;
}

const examples = [
    ['https://s3.eu-west-1.amazonaws.com', 'eu-west-1'],
    ['https://nyc3.digitaloceanspaces.com', 'nyc3'],
    ['https://<account>.r2.cloudflarestorage.com', 'auto'],
    ['https://s3.us-west-004.backblazeb2.com', 'us-west-004'],
    ['https://s3.eu-central-1.wasabisys.com', 'eu-central-1'],
    ['https://minio.example.com', 'us-east-1'],
];

/** The usual slip: a service shows the bucket's own address, which already starts with the bucket. */
function withoutBucket(endpoint: string, bucket: string): string | null {
    const start = `https://${bucket.trim()}.`;
    return bucket.trim() && endpoint.trim().startsWith(start) ? `https://${endpoint.trim().slice(start.length)}` : null;
}

function ConnectionForm({
    connection,
    onClose,
    onBusy,
}: {
    connection: StorageConnection | null;
    onClose: () => void;
    onBusy: (busy: boolean) => void;
}) {
    const form = useForm<StorageForm>({
        name: connection?.name ?? '',
        endpoint: connection?.endpoint ?? '',
        region: connection?.region ?? '',
        bucket: connection?.bucket ?? '',
        prefix: connection?.prefix ?? '',
        access_key: '',
        secret_key: '',
    });
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const shorter = withoutBucket(form.data.endpoint, form.data.bucket);

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        const need = (field: keyof StorageForm, message: string) => (form.data[field].trim() ? undefined : message);
        const problems = compact<keyof StorageForm>({
            name: need('name', 'Give the connection a name.'),
            endpoint: need('endpoint', 'Enter the endpoint.'),
            region: need('region', 'Enter the region.'),
            bucket: need('bucket', 'Enter the bucket name.'),
            access_key: connection ? undefined : need('access_key', 'Enter the access key.'),
            secret_key: connection ? undefined : need('secret_key', 'Enter the secret key.'),
        });
        form.clearErrors();
        if (Object.keys(problems).length > 0) {
            form.setError(problems as Record<keyof StorageForm, string>);
            focusError();
            return;
        }
        const options = {
            preserveScroll: true,
            onStart: () => onBusy(true),
            onFinish: () => onBusy(false),
            onSuccess: onClose,
            onError: focusError,
        };
        if (connection) {
            form.put(`${BASE}/${connection.id}`, options);
        } else {
            form.post(BASE, options);
        }
    }

    const input = (
        field: keyof StorageForm,
        label: string,
        hint: string | undefined,
        props: Partial<Parameters<typeof TextInput>[0]> = {},
    ) => (
        <Field label={label} hint={hint} error={form.errors[field]} className="min-w-0">
            {({ id, describedBy, invalid }) => (
                <TextInput
                    id={id}
                    mono
                    aria-describedby={describedBy}
                    aria-invalid={invalid}
                    value={form.data[field]}
                    onChange={(event) => {
                        form.setData(field, event.target.value);
                        if (form.errors[field]) form.clearErrors(field);
                    }}
                    autoComplete="off"
                    autoCapitalize="none"
                    spellCheck={false}
                    {...props}
                />
            )}
        </Field>
    );

    return (
        <form ref={formRef} onSubmit={submit} noValidate className="flex flex-col gap-5">
            <div className="flex flex-col gap-4">
                {input('name', 'Name', undefined, {
                    mono: false,
                    maxLength: 60,
                    placeholder: 'Backups',
                    autoCapitalize: 'sentences',
                })}
                <div className="flex flex-col gap-2">
                    {input(
                        'endpoint',
                        'Endpoint',
                        shorter ? `This starts with the bucket name. Most services need ${shorter}` : undefined,
                        { type: 'url', inputMode: 'url', placeholder: 'https://s3.example.com' },
                    )}
                    <details className="text-[12px] text-fg-muted">
                        <summary className="flex w-fit cursor-pointer items-center rounded-sm underline decoration-line-strong underline-offset-4 hover:text-fg pointer-coarse:min-h-11">
                            Endpoint and region examples
                        </summary>
                        <ul className="mt-2 flex flex-col gap-1.5 rounded-md border border-line-muted bg-sunken px-3 py-2.5">
                            {examples.map(([endpoint, region]) => (
                                <li
                                    key={endpoint}
                                    className="flex flex-wrap justify-between gap-x-3 font-mono text-[11px] [overflow-wrap:anywhere]"
                                >
                                    <span className="min-w-0 text-fg-2">{endpoint}</span>
                                    <span>{region}</span>
                                </li>
                            ))}
                        </ul>
                    </details>
                </div>
                <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                    {input('bucket', 'Bucket', undefined, { maxLength: 63, placeholder: 'acme-files' })}
                    {input('region', 'Region', undefined, { maxLength: 64, placeholder: 'eu-west-1' })}
                </div>
                {input('prefix', 'Folder (optional)', 'Keeps everything in one folder of the bucket.', {
                    maxLength: 200,
                    placeholder: 'shop/uploads',
                })}
                {input(
                    'access_key',
                    'Access key',
                    connection
                        ? `Leave it empty to keep the current one${connection.key_hint ? ` (${connection.key_hint})` : ''}.`
                        : undefined,
                    { maxLength: 256 },
                )}
                {input('secret_key', 'Secret key', connection ? 'Leave it empty to keep the current one.' : undefined, {
                    type: 'password',
                    autoComplete: 'new-password',
                    maxLength: 256,
                })}
            </div>
            <ActionBar cancel={onClose} busy={form.processing}>
                <Button type="submit" variant="primary" loading={form.processing} loadingText="Saving and testing…">
                    {connection ? 'Save' : 'Connect and test'}
                </Button>
            </ActionBar>
        </form>
    );
}
