import { SitesView } from '@/components/backups/BackupSites';
import { useLivePoll } from '@/hooks/useLivePoll';
import { firstUnfinished } from '@/lib/safety';
import type { ServerBackups as Backups } from '@/types/pages';

/** The Backups page, for the sites of this server. */
export function ServerBackups({ backups }: { backups: Backups }) {
    const { sites, backup_key: key } = backups;
    useLivePoll(
        sites.some((site) => site.active || firstUnfinished(site)),
        10000,
        ['backups'],
        'pause',
    );
    return (
        <SitesView
            sites={sites}
            nights={backups.nights}
            summary={backups.summary}
            ofServer
            withoutDatabase={backups.without_database}
            storage={backups.storage}
            keyProps={{ backupKey: key, canDownload: backups.can_download_key, reload: ['backups'] }}
            canPlan={backups.can_plan}
            canManage={backups.can_manage}
        />
    );
}
