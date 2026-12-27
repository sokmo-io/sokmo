import { ServerSecurity } from '@/components/security/ServerSecurity';
import { SitesList } from '@/components/SitesList';
import type { ChecklistItem } from '@/components/Steps';
import type { serverAnswer } from '@/lib/serverState';
import type { SiteRow } from '@/types/models';
import type { ServerShowPageProps } from '@/types/pages';

import { Access } from './Access';
import type { FixKind } from './FixDialog';
import { NoSites, Overview } from './Overview';
import { ServerBackups } from './ServerBackups';
import { ServerDatabases } from './ServerDatabases';
import { ServerLogs } from './ServerLogs';
import { Settings } from './Settings';
import { Tuning } from './Tuning';
import { Updates } from './Updates';

/** The open tab of a server that is set up. Until its host key is known there are none, and all is one page. */
export function ServerTabPanel({
    page,
    answer,
    setup,
    onFix,
}: {
    page: ServerShowPageProps;
    answer: ReturnType<typeof serverAnswer>;
    /** The steps of its setup, for the settings. */
    setup: ChecklistItem[];
    onFix: (kind: FixKind) => void;
}) {
    const { server, sites, tab = null, can_manage: canManage } = page;
    return (
        <>
            {(tab === null || tab === 'overview') && (
                <Overview key={server.id} page={page} answer={answer} onFix={onFix} />
            )}
            {tab === 'sites' && sites.length > 0 && (
                <SitesList key={server.id} server={server} sites={sites as SiteRow[]} />
            )}
            {tab === 'sites' && sites.length === 0 && <NoSites server={server} manage={canManage} />}
            {tab === 'databases' && <ServerDatabases key={server.id} page={page} />}
            {tab === 'backups' && page.backups && <ServerBackups key={server.id} backups={page.backups} />}
            {(tab === null || tab === 'access') && <Access key={`access-${server.id}`} page={page} />}
            {tab === 'security' && page.security && (
                <ServerSecurity key={`security-${server.id}`} server={server} report={page.security} />
            )}
            {(tab === null || tab === 'updates') && (
                <Updates key={`updates-${server.id}`} page={page} onFix={canManage ? onFix : undefined} />
            )}
            {tab === 'tuning' && page.tuning && (
                <Tuning key={`tuning-${server.id}`} server={server} report={page.tuning} manage={canManage} />
            )}
            {tab === 'logs' && page.logs && <ServerLogs key={`logs-${server.id}`} page={page} logs={page.logs} />}
            {(tab === null || tab === 'settings') && (
                <Settings key={`settings-${server.id}`} page={page} setup={setup} />
            )}
        </>
    );
}
