import { tile } from '@/components/Tile';
import { router, useForm } from '@inertiajs/react';
import { useRef, useState, type ComponentPropsWithRef, type FormEvent, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { Field, TextInput } from '@/components/Field';
import { Banner, FormAlert } from '@/components/FormAlert';
import { NextStep } from '@/components/FirstRun';
import { ChevronRight, Plus } from '@/components/icons';
import { PageHeader } from '@/components/PageHeader';
import { PasswordInput } from '@/components/PasswordInput';
import { Fact, Facts, PhoneRow } from '@/components/Phone';
import { StatusPill } from '@/components/Badge';
import { StorageMark } from '@/components/StorageMark';
import { Time } from '@/components/Time';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { useShownBusy } from '@/hooks/useShownBusy';
import { useRoomy } from '@/hooks/useWide';
import { Context, FormLayout } from '@/layouts/FormLayout';
import { cn } from '@/lib/cn';
import { formatBytes, formatList, formatNumber, plural, pluralWord } from '@/lib/format';
import { notAPassword } from '@/lib/notAPassword';
import { storageOf } from '@/lib/storages';
import { compact } from '@/lib/validate';
import type { StorageConnection } from '@/types/models';
import type { StorageIndexPageProps } from '@/types/pages';

const BASE = '/storage';
const about = 'Connect S3-compatible buckets once, for your backups and for the files of your sites.';

export default function StorageIndex({ connections, can_manage }: StorageIndexPageProps) {
    const [editing, setEditing] = useState<StorageConnection | 'new' | null>(null);
    const roomy = useRoomy();

    return (
        <>
            <PageHeader
                title="Storage"
                crumbs={[{ label: 'Connections', href: '/connections' }, { label: 'Storage' }]}
                description={roomy && about}
            />
            <FormLayout
                aside={
                    <Context icon="backup" title="Keys and access" fold="What a key needs, and how a site uses it">
                        {!roomy && <p>{about}</p>}
                        <p>
                            Make a key that reaches only this bucket, and may read, write, list and delete there. Keys
                            are encrypted, and the secret is never shown again.
                        </p>
                        <p>
                            Use one key for backups and another one for sites. To use a bucket on a site, open the
                            site’s Environment tab and choose “Use storage”. Sokmo writes the keys to its .env.
                        </p>
                    </Context>
                }
            >
                <NextStep after="storage" />
                {!can_manage && (
                    <Banner folded tone="info" title="Read only">
                        Only owners and admins of this team can add, change, test or remove connections.
                    </Banner>
                )}

                <SharedStorage connections={connections} />

                <section aria-labelledby="connections-title" className="flex min-w-0 flex-col">
                    {connections.length === 0 ? (
                        <>
                            <h2 id="connections-title" className="sr-only">
                                Buckets
                            </h2>
                            <EmptyState
                                art="storage"
                                title="No storage connected"
                                level="h3"
                                guide={can_manage && 'storage'}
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
                                title="Buckets"
                                icon="backup"
                                description={`${connections.length} connected`}
                                actions={
                                    can_manage && (
                                        <Button size="sm" icon={Plus} onClick={() => setEditing('new')}>
                                            Connect a bucket
                                        </Button>
                                    )
                                }
                            />
                            <ul className="divide-y divide-line-muted border-t border-line">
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
        </>
    );
}

const NAMED = 3;

/** Sites that got the key or the bucket of the backups before Sokmo kept the two apart. */
function SharedStorage({ connections }: { connections: StorageConnection[] }) {
    const sites = [...new Set(connections.flatMap((connection) => connection.sites_with_key))];
    if (sites.length === 0) return null;
    const more = sites.length - NAMED;
    return (
        <Banner
            folded
            tone="warning"
            title={`${plural(sites.length, 'site')} ${pluralWord(sites.length, 'shares', 'share')} storage with your backups`}
        >
            {more > 0 ? `${sites.slice(0, NAMED).join(', ')} and ${formatNumber(more)} more` : formatList(sites)}{' '}
            {pluralWord(sites.length, 'has', 'have')} the key or the bucket of your backups in the .env. Connect a
            second bucket for the {pluralWord(sites.length, 'site')}, with a key of its own, and choose it there with
            “Use storage”. Then make a new key for the backups, save it here with Edit, and end the old key.
        </Banner>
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
    const testing = useShownBusy(busy === 'test');
    const [removing, setRemoving] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const failed = Boolean(connection.test_error);
    const roomy = useRoomy();
    const [open, setOpen] = useState(false);

    function options(kind: 'test' | 'remove') {
        return {
            preserveScroll: true,
            onStart: () => {
                setBusy(kind);
                setError(null);
            },
            onError: (errors: Record<string, string>) => {
                setError(Object.values(errors)[0] ?? 'That didn’t work. Try again.');
                setOpen(true);
            },
            onFinish: () => {
                setBusy(null);
                setRemoving(false);
            },
        };
    }

    // One dialog at a time: a no leads back to the details.
    function keep() {
        setRemoving(false);
        setOpen(true);
    }

    const question = canManage && (
        <Dialog
            open={removing}
            onClose={keep}
            locked={busy !== null}
            title={`Remove ${connection.name}?`}
            description={
                connection.backups > 0
                    ? `It holds ${plural(connection.backups, 'backup')}. Delete ${connection.backups === 1 ? 'it' : 'them'} on the Backups page first.`
                    : 'Files in the bucket stay. Sites that use it keep working, because the keys are in their own .env. To end their access, delete the key at your storage service.'
            }
        >
            <ActionBar cancel={keep} busy={busy !== null} focusCancel>
                {connection.backups > 0 ? (
                    <Button href="/backups" variant="primary">
                        Open Backups
                    </Button>
                ) : (
                    <Button
                        variant="destructive"
                        loading={busy === 'remove'}
                        loadingText="Removing"
                        onClick={() => router.delete(`${BASE}/${connection.id}`, options('remove'))}
                    >
                        Remove connection
                    </Button>
                )}
            </ActionBar>
        </Dialog>
    );

    const chip = (
        <StatusPill tone={!connection.tested_at ? 'neutral' : failed ? 'bad' : 'ok'}>
            {!connection.tested_at ? 'Not tested' : failed ? 'Failed' : 'Works'}
        </StatusPill>
    );
    const bucket = connection.bucket + (connection.prefix ? `/${connection.prefix}` : '');
    const storage = storageOf(connection.endpoint, connection.region);
    const service = storage.place ? `${storage.name}, ${storage.place}` : storage.name;
    const { what, more } = holds(connection);
    const mark = (
        <span
            aria-hidden="true"
            className={cn(roomy ? tile.lg : tile.md, 'border border-line-strong bg-subtle text-fg-2')}
        >
            <StorageMark endpoint={connection.endpoint} size={roomy ? 20 : 18} />
        </span>
    );
    const tested = connection.tested_at && <Time at={connection.tested_at} />;

    return (
        <li>
            {roomy ? (
                <button
                    type="button"
                    aria-haspopup="dialog"
                    onClick={() => setOpen(true)}
                    className="focus-inset flex w-full cursor-pointer items-center gap-4 px-4 py-4 text-left transition-colors duration-[120ms] hover:bg-hover"
                >
                    {mark}
                    <span className="flex min-w-0 flex-[3_1_0] flex-col gap-0.5">
                        <span className="text-[13px] leading-5 font-semibold [overflow-wrap:anywhere] text-fg">
                            {connection.name}
                        </span>
                        <span className="text-[12.5px] leading-[18px] [overflow-wrap:anywhere] text-fg-2">
                            {service}
                        </span>
                        <span className="font-mono text-[11px] leading-4 [overflow-wrap:anywhere] text-fg-muted">
                            {bucket}
                        </span>
                    </span>
                    <span className="flex min-w-0 flex-[2_1_0] flex-col gap-0.5">
                        <span className="text-[12.5px] leading-[18px] font-medium [overflow-wrap:anywhere] text-fg">
                            {what}
                        </span>
                        <span className="nums text-[11.5px] leading-4 [overflow-wrap:anywhere] text-fg-muted">
                            {more}
                        </span>
                    </span>
                    <span className="flex w-24 shrink-0 flex-col items-start gap-1 text-[11.5px] leading-4 text-fg-muted">
                        {chip}
                        {tested}
                    </span>
                    <ChevronRight size={16} aria-hidden="true" className="shrink-0 text-fg-subtle" />
                </button>
            ) : (
                <PhoneRow
                    lead={mark}
                    title={connection.name}
                    end={chip}
                    line={what}
                    lineEnd={connection.tested_at && <Time at={connection.tested_at} mode="short" />}
                    onClick={() => setOpen(true)}
                />
            )}
            <Dialog
                open={open}
                onClose={() => setOpen(false)}
                title={connection.name}
                description={service}
                closeButton
            >
                <div
                    aria-live="polite"
                    aria-busy={busy === 'test' || undefined}
                    className={cn('flex flex-col gap-3 transition-opacity duration-150', testing && 'opacity-60')}
                >
                    {failed && (
                        <p className="text-[13px] [overflow-wrap:anywhere] text-danger-fg">{connection.test_error}</p>
                    )}
                    <Facts>
                        <Fact name="Last test">
                            <span className="inline-flex items-center gap-2">
                                {tested} {chip}
                            </span>
                        </Fact>
                        <Fact name="Holds">
                            {what}
                            {more && <span className="nums block text-[12px] text-fg-muted">{more}</span>}
                        </Fact>
                        <Fact name="Bucket">{bucket}</Fact>
                        <Fact name="Endpoint">{connection.endpoint}</Fact>
                        <Fact name="Region">{connection.region}</Fact>
                        {connection.key_hint && <Fact name="Key">{connection.key_hint}</Fact>}
                    </Facts>
                </div>
                <FormAlert messages={[error]} />
                {canManage && (
                    <div className="flex flex-wrap justify-end gap-2">
                        <Button
                            variant="danger"
                            disabled={busy !== null}
                            onClick={() => {
                                setOpen(false);
                                setRemoving(true);
                            }}
                        >
                            Remove
                        </Button>
                        <Button
                            variant="default"
                            disabled={busy !== null}
                            onClick={() => {
                                setOpen(false);
                                onEdit();
                            }}
                        >
                            Edit
                        </Button>
                        <Button
                            onClick={() => router.post(`${BASE}/${connection.id}/test`, {}, options('test'))}
                            loading={busy === 'test'}
                            loadingText="Testing"
                            disabled={busy === 'remove'}
                        >
                            Test connection
                        </Button>
                    </div>
                )}
            </Dialog>
            {question}
        </li>
    );
}

/** What is in a bucket, in one sentence and the facts to it. */
function holds({ copies, sites, backups }: StorageConnection): { what: string; more: ReactNode } {
    if (copies.sites > 0 || copies.panel) {
        const whose = [copies.sites > 0 && plural(copies.sites, 'site'), copies.panel && 'Sokmo'].filter(Boolean);
        return {
            what: `Copies of ${whose.join(' and ')}`,
            more: (
                <>
                    {formatBytes(copies.bytes)}
                    {copies.newest && (
                        <>
                            , newest <Time at={copies.newest} mode="near" />
                        </>
                    )}
                </>
            ),
        };
    }
    if (sites.length > 0) {
        return {
            what: `Used by ${plural(sites.length, 'site')}`,
            more: sites.length > 2 ? `${sites[0]} and ${formatNumber(sites.length - 1)} more` : formatList(sites),
        };
    }
    if (backups > 0) return { what: 'No finished copy', more: `${plural(backups, 'backup')} on the way in or out` };
    return { what: 'Not used yet', more: 'For backups, or for the files of a site' };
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
            size="lg"
            title={connection ? `Edit ${connection.name}` : 'Connect a bucket'}
            description={
                connection
                    ? 'Sokmo tests the bucket again after a change. Sites keep the old keys until you choose “Use storage” on them again.'
                    : 'Sokmo writes, reads and deletes one small file first, and saves the connection when that works.'
            }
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
    const [anyway, setAnyway] = useState(false);
    /** The test ran and failed. Without it, the errors are about what was typed. */
    const testFailed = (form.errors as Record<string, string | undefined>).test;
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const held = (connection?.backups ?? 0) > 0;
    const shorter = withoutBucket(form.data.endpoint, form.data.bucket);

    function submit(anyway: boolean) {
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
        setAnyway(anyway);
        form.transform((data) => ({ ...data, save_anyway: anyway }));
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
            {({ id, describedBy, invalid }) => {
                const all: ComponentPropsWithRef<typeof TextInput> = {
                    id,
                    mono: true,
                    'aria-describedby': describedBy,
                    'aria-invalid': invalid,
                    value: form.data[field],
                    onChange: (event) => {
                        form.setData(field, event.target.value);
                        if (form.errors[field]) form.clearErrors(field);
                    },
                    autoComplete: 'off',
                    autoCapitalize: 'none',
                    spellCheck: false,
                    ...notAPassword,
                    ...props,
                };
                return field === 'secret_key' ? <PasswordInput what="secret key" {...all} /> : <TextInput {...all} />;
            }}
        </Field>
    );

    return (
        <form
            ref={formRef}
            onSubmit={(event: FormEvent<HTMLFormElement>) => {
                event.preventDefault();
                submit(false);
            }}
            noValidate
            className="flex flex-col gap-5"
        >
            <div className="flex flex-col gap-4">
                {input('name', 'Name', undefined, {
                    mono: false,
                    maxLength: 60,
                    placeholder: 'Backups',
                    autoCapitalize: 'sentences',
                })}
                {input(
                    'endpoint',
                    'Endpoint',
                    shorter
                        ? `This starts with the bucket name. Most services need ${shorter}`
                        : held
                          ? 'It holds backups, so it can’t change.'
                          : 'The S3 address your storage service shows, without the bucket.',
                    { type: 'url', inputMode: 'url', placeholder: 'https://s3.example.com', readOnly: held },
                )}
                <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                    {input(
                        'bucket',
                        'Bucket',
                        held ? 'It holds backups, so it can’t change.' : 'The exact name, not its address.',
                        {
                            readOnly: held,
                            maxLength: 63,
                            placeholder: 'acme-files',
                        },
                    )}
                    {input('region', 'Region', 'No region? Try auto or us-east-1.', {
                        maxLength: 64,
                        placeholder: 'eu-west-1',
                    })}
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
                    autoComplete: 'new-password',
                    maxLength: 256,
                })}
            </div>
            <FormAlert messages={[testFailed]} />
            <ActionBar cancel={onClose} busy={form.processing} className="flex-wrap!">
                {testFailed && (
                    <Button
                        variant="default"
                        onClick={() => submit(true)}
                        loading={form.processing && anyway}
                        loadingText="Saving"
                        disabled={form.processing && !anyway}
                    >
                        Save anyway
                    </Button>
                )}
                <Button
                    type="submit"
                    variant="primary"
                    loading={form.processing && !anyway}
                    loadingText="Testing"
                    disabled={form.processing && anyway}
                >
                    {testFailed ? 'Test again' : connection ? 'Test and save' : 'Connect and test'}
                </Button>
            </ActionBar>
        </form>
    );
}
