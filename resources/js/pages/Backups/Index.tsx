import { usePage } from '@inertiajs/react';

import { BackupList, KeyCard, KeyNotice, backupActive } from '@/components/Backups';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { PageHeader } from '@/components/PageHeader';
import { useLivePoll } from '@/hooks/useLivePoll';
import { Context, FormLayout } from '@/layouts/FormLayout';
import type { BackupsIndexPageProps } from '@/types/pages';

const reload = ['backup_key'];

export default function BackupsIndex({
    backups,
    newer_page,
    older_page,
    backup_key,
    can_download_key,
    can_stop,
    can_manage,
}: BackupsIndexPageProps) {
    const { url } = usePage();
    const paged = new URLSearchParams(url.split('?')[1]).has('cursor');
    useLivePoll(backups.some(backupActive), 3000, ['backups', 'newer_page', 'older_page'], 'pause');
    const keyProps = { backupKey: backup_key, canDownload: can_download_key, reload };

    return (
        <>
            <PageHeader title="Backups" description="Encrypted copies of your sites’ databases, in your own storage." />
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
                <KeyNotice {...keyProps} />
                {backups.length === 0 ? (
                    <EmptyState
                        art={paged ? 'search' : 'storage'}
                        title={paged ? 'There are no backups this far back' : 'No backups yet'}
                        action={
                            <EmptyStateAction href={paged ? '/backups' : '/sites'}>
                                {paged ? 'View the newest' : 'Open your sites'}
                            </EmptyStateAction>
                        }
                    >
                        {paged
                            ? 'Newer ones are on the first page.'
                            : 'Open a site and choose Backups to make the first one.'}
                    </EmptyState>
                ) : (
                    <Card as="section" aria-labelledby="backups-title">
                        <CardHeader
                            id="backups-title"
                            icon="history"
                            title="All sites"
                            description="Newest first, also of sites you removed"
                        />
                        <BackupList backups={backups} showSite canStop={can_stop} canManage={can_manage} />
                    </Card>
                )}
                {(newer_page || older_page) && (
                    <nav aria-label="Pages" className="flex items-center justify-between gap-2">
                        {newer_page ? (
                            <Button variant="default" href={newer_page}>
                                Newer
                            </Button>
                        ) : (
                            <span />
                        )}
                        {older_page && (
                            <Button variant="default" href={older_page}>
                                Older
                            </Button>
                        )}
                    </nav>
                )}
            </FormLayout>
        </>
    );
}
