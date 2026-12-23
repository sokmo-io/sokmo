import { KeyNotice } from '@/components/Backups';
import { SitesView } from '@/components/backups/BackupSites';
import { useLivePoll } from '@/hooks/useLivePoll';
import type { ServerBackups as Backups } from '@/types/pages';

/** The Backups page, for the sites of this server. */
export function ServerBackups({ backups }: { backups: Backups }) {
    const { sites, backup_key: key } = backups;
    useLivePoll(
        sites.some((site) => site.active),
        10000,
        ['backups'],
        'pause',
    );
    return (
        <>
            <KeyNotice backupKey={key} canDownload={backups.can_download_key} reload={['backups']} />
            <SitesView
                sites={sites}
                nights={backups.nights}
                summary={backups.summary}
                ofServer
                withoutDatabase={backups.without_database}
                storage={backups.storage}
                ready={Boolean(key?.downloaded_at)}
                canPlan={backups.can_plan}
                canManage={backups.can_manage}
            />
        </>
    );
}
