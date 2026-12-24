import { useForm } from '@inertiajs/react';
import { useState, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { CheckboxCard } from '@/components/Checkbox';
import { Dialog } from '@/components/Dialog';
import { Field } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import type { SiteStorage } from '@/types/models';
import { Picker } from '@/components/Picker';
import { OpenRow } from '@/components/PhoneRows';

const KEYS = [
    'FILESYSTEM_DISK',
    'AWS_ACCESS_KEY_ID',
    'AWS_SECRET_ACCESS_KEY',
    'AWS_DEFAULT_REGION',
    'AWS_BUCKET',
    'AWS_ENDPOINT',
    'AWS_USE_PATH_STYLE_ENDPOINT',
];

interface AttachStorageProps {
    siteId: string;
    connections: SiteStorage[];
    /** The names of the keys the site has. */
    existing: string[];
    /** The site runs a release, so it can restart. */
    live: boolean;
    healthPath: string;
    disabled?: boolean;
    /** A row under the keys, on a phone. */
    row?: boolean;
}

/** Points a site at one of the team's buckets: one choice, and Sokmo writes the .env keys. */
export function AttachStorage({
    siteId,
    connections,
    existing,
    live,
    healthPath,
    disabled,
    row = false,
}: AttachStorageProps) {
    const [open, setOpen] = useState(false);
    const free = connections.filter((connection) => !connection.for_backups);
    const form = useForm({ connection: free[0]?.id ?? '', restart: live });
    const chosen = free.find((connection) => connection.id === form.data.connection) ?? free[0];
    const errors = form.errors as Record<string, string | undefined>;
    const written = chosen?.prefix ? [...KEYS, 'AWS_PREFIX'] : KEYS;
    const replaced = written.filter((key) => existing.includes(key));
    const added = written.filter((key) => !existing.includes(key));
    const removed = !chosen?.prefix && existing.includes('AWS_PREFIX');

    function show() {
        form.clearErrors();
        form.setData({ connection: chosen?.id ?? '', restart: live });
        setOpen(true);
    }

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        form.transform((data) => ({ connection: chosen?.id, restart: live && data.restart }));
        form.post(`/sites/${siteId}/storage`, { preserveScroll: true, onSuccess: () => setOpen(false) });
    }

    return (
        <>
            {row ? (
                <OpenRow name="Use storage" onClick={show} />
            ) : (
                <Button
                    size="sm"
                    variant="default"
                    icon="backup"
                    className="tap-compact pointer-coarse:h-8!"
                    aria-haspopup="dialog"
                    onClick={show}
                >
                    Use storage
                </Button>
            )}
            <Dialog
                open={open}
                onClose={() => setOpen(false)}
                locked={form.processing}
                title="Use storage on this site"
                description={
                    chosen
                        ? 'Sokmo writes the bucket and its keys to the site’s .env. Anyone who can log in to the site can read them.'
                        : connections.length > 0
                          ? 'Your storage is for backups. Connect a second bucket for this site, with a key of its own.'
                          : 'No bucket is connected to this team yet. Connect one on the Storage page, then come back here.'
                }
            >
                {chosen ? (
                    <form onSubmit={submit} className="flex flex-col gap-5" noValidate>
                        <div className="flex flex-col gap-4">
                            <Field
                                label="Storage connection"
                                hint={`Bucket ${chosen.bucket}${chosen.prefix ? `, folder ${chosen.prefix}` : ''}`}
                                error={errors.connection}
                            >
                                {({ id, describedBy, invalid }) => (
                                    <Picker
                                        label="Storage connection"
                                        id={id}
                                        describedBy={describedBy}
                                        invalid={invalid}
                                        value={chosen.id}
                                        options={connections.map(({ id, name, for_backups }) => ({
                                            value: id,
                                            label: name,
                                            disabled: for_backups,
                                            detail: for_backups && (
                                                <span className="text-[11.5px] leading-normal text-fg-muted">
                                                    For your backups. A site needs a bucket with a key of its own.
                                                </span>
                                            ),
                                        }))}
                                        onChange={(id) => form.setData('connection', id)}
                                    />
                                )}
                            </Field>
                            <div className="flex flex-col gap-2 rounded-md border border-line-muted bg-sunken px-3 py-2.5 text-[12px]">
                                <KeyList label="Adds" keys={added} />
                                <KeyList label="Replaces" keys={replaced} />
                                <KeyList label="Removes" keys={removed ? ['AWS_PREFIX'] : []} />
                            </div>
                            <p className="text-[12px] leading-normal text-fg-muted">
                                The app needs S3 support built in. In Laravel for Rust, turn on the{' '}
                                <code className="font-mono text-[11px] text-fg">s3</code> feature and deploy first.
                                {existing.includes('AWS_ACCESS_KEY_ID') &&
                                    ' If its queue or email uses the same AWS keys, they get the new ones too.'}
                                {existing.includes('AWS_URL') &&
                                    ' AWS_URL stays as it is: check that it fits this bucket.'}
                            </p>
                            {live && (
                                <CheckboxCard
                                    label="Restart after saving"
                                    description={`Restart the web service, workers and scheduler, then check ${healthPath} once. Requests may briefly fail.`}
                                    checked={form.data.restart}
                                    onCheckedChange={(restart) => form.setData('restart', restart)}
                                    disabled={form.processing}
                                />
                            )}
                            <FormAlert messages={[errors.key, errors.value]} />
                        </div>
                        <ActionBar cancel={() => setOpen(false)} busy={form.processing}>
                            <Button
                                type="submit"
                                variant="primary"
                                loading={form.processing}
                                loadingText="Saving"
                                disabled={disabled}
                            >
                                {live && form.data.restart ? 'Save and restart' : 'Save'}
                            </Button>
                        </ActionBar>
                    </form>
                ) : (
                    <ActionBar cancel={() => setOpen(false)}>
                        <Button href="/storage" variant="primary">
                            Open Storage
                        </Button>
                    </ActionBar>
                )}
            </Dialog>
        </>
    );
}

function KeyList({ label, keys }: { label: string; keys: string[] }) {
    if (keys.length === 0) return null;
    return (
        <p className="flex flex-wrap gap-x-2 gap-y-0.5">
            <span className="w-16 shrink-0 text-fg-muted">{label}</span>
            <span className="min-w-0 flex-1 font-mono text-[11px] leading-[18px] text-fg [overflow-wrap:anywhere]">
                {keys.join(', ')}
            </span>
        </p>
    );
}
