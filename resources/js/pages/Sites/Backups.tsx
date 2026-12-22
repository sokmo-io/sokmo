import { router, useForm } from '@inertiajs/react';
import { useEffect, useState, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { BackupList, KeyCard, KeyNotice, backupActive } from '@/components/Backups';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { Field, Select } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { Time } from '@/components/Time';
import { useLivePoll } from '@/hooks/useLivePoll';
import { Context, FormLayout } from '@/layouts/FormLayout';
import { formatBytes } from '@/lib/format';
import type { StorageOption } from '@/types/models';
import type { SiteBackups } from '@/types/pages';

const reload = ['backups'];

export function BackupsPanel({
    siteId,
    ready,
    backups,
}: {
    siteId: string;
    /** The site is set up, so it has a database. */
    ready: boolean;
    backups?: SiteBackups | null;
}) {
    const [asking, setAsking] = useState(false);
    useEffect(() => router.reload({ only: reload }), [siteId]);
    const active = backups?.rows.some(backupActive) ?? false;
    useLivePoll(active, 3000, reload, 'pause');

    if (!backups) {
        return (
            <Card>
                <CardHeader
                    title={backups === undefined ? 'Backups' : 'No database'}
                    icon="database"
                    description={backups === undefined ? 'Reading the backups…' : 'This site has no managed database.'}
                />
            </Card>
        );
    }

    const { rows, last_good, storage, can_start, can_manage } = backups;
    const keyProps = { backupKey: backups.backup_key, canDownload: backups.can_download_key, reload };
    const keySaved = Boolean(backups.backup_key?.downloaded_at);
    const start = can_start && ready && keySaved && storage.length > 0 && (
        <Button
            size="sm"
            variant="primary"
            icon="backup"
            aria-haspopup="dialog"
            disabled={active}
            onClick={() => setAsking(true)}
        >
            Back up now
        </Button>
    );

    return (
        <>
            <FormLayout
                aside={
                    <>
                        <KeyCard {...keyProps} />
                        <Context icon="help" title="Good to know">
                            <p>
                                Sokmo does not test backups yet. Restore one by hand now and then, so you know that it
                                works.
                            </p>
                            <p>A backup holds the database only. Uploaded files are not in it.</p>
                        </Context>
                    </>
                }
            >
                {ready && storage.length > 0 && <KeyNotice {...keyProps} />}
                {rows.length > 0 ? (
                    <Card as="section" aria-labelledby="site-backups-title">
                        <CardHeader
                            id="site-backups-title"
                            icon="history"
                            title="Backups"
                            description={
                                last_good?.finished_at ? (
                                    <>
                                        Last good backup <Time at={last_good.finished_at} focusable />
                                        {last_good.bytes !== null && `, ${formatBytes(last_good.bytes)}`}
                                    </>
                                ) : (
                                    'No good backup yet'
                                )
                            }
                            actions={start}
                        />
                        <BackupList backups={rows} canStop={can_start} canManage={can_manage} />
                    </Card>
                ) : (
                    <EmptyState
                        art="storage"
                        level="h3"
                        title={storage.length === 0 ? 'Connect a bucket first' : 'No backups yet'}
                        action={
                            storage.length === 0
                                ? can_manage && <EmptyStateAction href="/storage">Open Storage</EmptyStateAction>
                                : start
                        }
                    >
                        {!ready
                            ? 'Finish the site setup first.'
                            : storage.length === 0
                              ? can_manage
                                  ? 'Backups go to an S3-compatible bucket of yours.'
                                  : 'Ask an owner or admin to connect a bucket. Backups go there.'
                              : 'A backup is a full copy of this site’s database, encrypted on the server before it leaves.'}
                    </EmptyState>
                )}
            </FormLayout>
            <StartDialog open={asking} onClose={() => setAsking(false)} siteId={siteId} storage={storage} />
        </>
    );
}

function StartDialog({
    open,
    onClose,
    siteId,
    storage,
}: {
    open: boolean;
    onClose: () => void;
    siteId: string;
    storage: StorageOption[];
}) {
    const form = useForm({ storage: '' });
    const chosen = storage.find((option) => option.id === form.data.storage) ?? storage[0];
    const errors = form.errors as Record<string, string | undefined>;

    function close() {
        form.clearErrors();
        onClose();
    }

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        form.transform(() => ({ storage: chosen?.id }));
        form.post(`/sites/${siteId}/backups`, { preserveScroll: true, onSuccess: close });
    }

    return (
        <Dialog
            open={open}
            onClose={close}
            locked={form.processing}
            title="Back up now"
            description="The site stays online. If you deploy meanwhile, the deploy goes first and the backup stops."
        >
            <form onSubmit={submit} noValidate className="flex flex-col gap-5">
                <Field
                    label="Storage connection"
                    hint={chosen && `Bucket ${chosen.bucket}${chosen.prefix ? `, folder ${chosen.prefix}` : ''}`}
                    error={errors.storage}
                >
                    {({ id, describedBy, invalid }) => (
                        <Select
                            id={id}
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            value={chosen?.id}
                            onChange={(event) => form.setData('storage', event.target.value)}
                        >
                            {storage.map((option) => (
                                <option key={option.id} value={option.id}>
                                    {option.name}
                                </option>
                            ))}
                        </Select>
                    )}
                </Field>
                <FormAlert messages={[errors.backup]} />
                <ActionBar cancel={close} busy={form.processing}>
                    <Button type="submit" variant="primary" loading={form.processing} loadingText="Starting…">
                        Back up now
                    </Button>
                </ActionBar>
            </form>
        </Dialog>
    );
}
