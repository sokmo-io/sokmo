import { router, usePage } from '@inertiajs/react';

import { notCovered } from '@/components/BackupPlan';
import { BackupList, KeyCard, KeyNotice, backupActive, useBackupDialogs } from '@/components/Backups';
import { fileInstead, PanelCopy, panelIsSafe } from '@/components/backups/PanelCopy';
import { SitesView } from '@/components/backups/BackupSites';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { PageHeader } from '@/components/PageHeader';
import { Segmented } from '@/components/Segmented';
import { useLivePoll } from '@/hooks/useLivePoll';
import { useSitesPoll } from '@/hooks/useSitesPoll';
import { useRoomy } from '@/hooks/useWide';
import { Context, FormLayout } from '@/layouts/FormLayout';
import { firstUnfinished } from '@/lib/safety';
import type { BackupsIndexPageProps } from '@/types/pages';

const reload = ['backup_key'];
const about = 'Encrypted copies of your sites’ databases, in your own storage.';
const views: Array<{ value: BackupsIndexPageProps['view']; label: string }> = [
    { value: 'sites', label: 'Sites' },
    { value: 'history', label: 'History' },
];

export default function BackupsIndex({
    view,
    sites,
    nights,
    summary,
    new_sites,
    without_database,
    storage,
    backups,
    newer_page,
    older_page,
    backup_key,
    can_download_key,
    can_plan,
    can_stop,
    can_manage,
    panel_copy = null,
}: BackupsIndexPageProps) {
    const { url } = usePage();
    const roomy = useRoomy();
    const paged = new URLSearchParams(url.split('?')[1]).has('cursor');
    const history = view === 'history';
    useLivePoll(backups.some(backupActive), 3000, ['backups', 'newer_page', 'older_page'], 'pause');
    useSitesPoll(
        sites.some((site) => site.active || firstUnfinished(site)),
        10000,
        ['nights', 'summary'],
        'pause',
    );
    const { ask, dialogs } = useBackupDialogs({
        backups,
        canManage: can_manage,
        starting: can_plan
            ? { storage, blocked: backup_key?.downloaded_at ? undefined : 'The backup key must be saved first' }
            : undefined,
    });
    const keyProps = { backupKey: backup_key, canDownload: can_download_key, reload, inFile: fileInstead(panel_copy) };
    const self = panel_copy && <PanelCopy copy={panel_copy} storage={storage} />;
    const safe = panel_copy !== null && panelIsSafe(panel_copy);

    return (
        <>
            <PageHeader
                title="Backups"
                description={roomy && about}
                actionsClassName="max-sm:w-full"
                actions={
                    <Segmented
                        label="View"
                        options={views}
                        value={view}
                        filter={false}
                        onChange={(next) => router.get(next === 'sites' ? '/backups' : `/backups?view=${next}`)}
                    />
                }
            />
            <FormLayout
                // The list of sites needs the width.
                asideAt="2xl"
                aside={
                    <>
                        {!fileInstead(panel_copy) && <KeyCard {...keyProps} />}
                        <Context icon="help" title="Good to know" fold="What is backed up, and how it is tested">
                            {!roomy && <p>{about}</p>}
                            <p>
                                Once a week Sokmo restores the newest copy of each site with a schedule, checks it and
                                removes it.
                            </p>
                            <p>{notCovered}</p>
                        </Context>
                    </>
                }
            >
                {!safe && self}
                {history && <KeyNotice {...keyProps} />}
                {!history ? (
                    <SitesView
                        sites={sites}
                        nights={nights}
                        summary={summary}
                        newSites={new_sites}
                        withoutDatabase={without_database}
                        storage={storage}
                        keyProps={keyProps}
                        canPlan={can_plan}
                        canManage={can_manage}
                    />
                ) : backups.length === 0 ? (
                    <EmptyState
                        art={paged ? 'search' : 'storage'}
                        title={paged ? 'There are no backups this far back' : 'No backups yet'}
                        guide={!paged && can_plan && 'backups'}
                        action={
                            <EmptyStateAction href={paged ? '/backups?view=history' : '/backups'}>
                                {paged ? 'View the newest' : 'See your sites'}
                            </EmptyStateAction>
                        }
                    >
                        {paged
                            ? 'Newer ones are on the first page.'
                            : 'Turn on a schedule, or open a site and back it up now.'}
                    </EmptyState>
                ) : (
                    <Card as="section" aria-labelledby="backups-title">
                        <CardHeader
                            id="backups-title"
                            icon="history"
                            title="All backups"
                            description="Newest first, also of sites you removed"
                        />
                        <BackupList
                            backups={backups}
                            showSite
                            canStop={can_stop}
                            onOpen={(backup) => ask('details', backup)}
                        />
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
                {safe && self}
            </FormLayout>
            {dialogs}
        </>
    );
}
