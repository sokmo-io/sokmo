import { useMemo } from 'react';

import { AppOutputNotice } from '@/components/logs/AppOutputNotice';
import { BuildPanel } from '@/components/build/BuildPanel';
import { Card, CardHeader } from '@/components/Card';
import { ProtectionPanel } from '@/components/protection/ProtectionPanel';
import { deployMarks } from '@/lib/logDigest';
import { mayBeRunning, USUAL_QUEUE } from '@/lib/queue';
import type { Readiness } from '@/lib/siteReadiness';
import { BackupsPanel, NoBackups } from '@/pages/Sites/Backups';
import { DatabaseFile, DatabasePanel } from '@/pages/Sites/Database';
import { EnvironmentPanel } from '@/pages/Sites/Environment';
import { LogsPanel } from '@/pages/Sites/Logs';
import { PhpPanel } from '@/pages/Sites/Php';
import { QueuePanel } from '@/pages/Sites/Queue';
import { RedisPanel } from '@/pages/Sites/Redis';
import { SettingsPanel } from '@/pages/Sites/Settings';
import type { SiteShowPageProps } from '@/types/pages';
import { Pushes } from './Pushes';
import { Releases } from './Releases';
import type { SiteRestart } from './restart';

interface Props {
    page: SiteShowPageProps;
    state: Readiness;
    canManage: boolean;
    canDeploy: boolean;
    /** A form on the tab has changes that are not saved. */
    onDirty: (dirty: boolean) => void;
    logSource: string;
    onLogSource: (source: string) => void;
    restart: SiteRestart;
    /** This person may restart the site, and nothing else works on it. */
    canRestart: boolean;
    errors?: Record<string, string | undefined>;
}

function Logs({
    page,
    state,
    canManage,
    locked,
    logSource,
    onLogSource,
}: Omit<Props, 'onDirty' | 'canDeploy'> & { locked: boolean }) {
    const { site, deployments, app_output, live_logs = false } = page;
    const marks = useMemo(() => deployMarks(deployments), [deployments]);
    return (
        <>
            {app_output && (
                <AppOutputNotice
                    key={site.id}
                    site={site}
                    output={app_output}
                    canManage={canManage}
                    locked={locked || state.deploying || state.environmentPending || state.setupBusy}
                />
            )}
            <LogsPanel
                key={`log-${site.id}`}
                siteId={site.id}
                name={site.name}
                source={logSource}
                streams={live_logs}
                marks={marks}
                server={site.server_id && `/servers/${site.server_id}`}
                onSourceChange={onLogSource}
            />
        </>
    );
}

function Database({ page }: { page: SiteShowPageProps }) {
    const { site, database_choice } = page;
    if (database_choice === 'file') return <DatabaseFile baseDir={site.base_dir} />;
    if (database_choice === 'none') {
        return (
            <Card>
                <CardHeader icon="database" title="No database" description="This site has no managed database." />
            </Card>
        );
    }
    return (
        <DatabasePanel
            site={site}
            database={page.database}
            disk={page.database_disk}
            access={page.ssh_access}
            host={page.database_host}
            passwordChange={page.database_login_change}
            canManage={page.can_manage}
        />
    );
}

function Backups({ page, state }: { page: SiteShowPageProps; state: Readiness }) {
    const { site, database_choice, backups } = page;
    if (database_choice !== 'none' && site.database_kind === 'sqlite') return <NoBackups />;
    return (
        <BackupsPanel
            key={site.id}
            siteId={site.id}
            siteName={site.name}
            domain={site.domain}
            serverName={site.server_name}
            hasDatabase={database_choice !== 'none'}
            ready={state.setup === 'ok' || Boolean(site.release_id)}
            backups={backups}
        />
    );
}

function Redis({ page, state, canManage, rollingBack }: Props & { rollingBack: boolean }) {
    const { site, redis } = page;
    if (!redis) return null;
    const waits = state.removing
        ? (site.finish_removal ?? 'Sokmo is removing this site.')
        : state.setupBusy
          ? 'The setup of the site has to end first.'
          : state.deploying || rollingBack
            ? 'A deploy is running. You can go on when it is done.'
            : state.environmentPending
              ? 'The environment is going to the server. You can go on in a moment.'
              : undefined;
    return (
        <RedisPanel
            key={site.id}
            page={redis}
            change={page.redis_change}
            now={page.redis_now}
            site={site}
            access={page.ssh_access}
            canManage={canManage}
            waits={waits}
        />
    );
}

function Queue({ page, canManage, canDeploy, restart, canRestart, errors }: Props) {
    return (
        <QueuePanel
            site={page.site}
            queue={page.queue ?? USUAL_QUEUE}
            status={page.queue_status}
            canDeploy={canDeploy}
            canManage={canManage}
            onRestart={canRestart && mayBeRunning(page.site) ? () => restart.ask('worker') : undefined}
            restartError={restart.error ?? errors?.daemon}
            worker={page.daemons.find((daemon) => daemon.kind === 'worker')}
            states={page.worker_states}
            horizon={page.horizon}
            horizonNow={page.horizon_now}
        />
    );
}

/** The tab of a site that is open. The overview is the page itself. */
export function SiteTabPanel(props: Props & { rollingBack: boolean }) {
    const { page, state, canManage, canDeploy, onDirty, rollingBack } = props;
    const { tab, site, php } = page;
    switch (tab) {
        case 'overview':
            return null;
        case 'deployments':
            return (
                <>
                    <Releases {...page} state={state} canDeploy={canDeploy} />
                    {page.pushes && <Pushes key={site.id} site={site} pushes={page.pushes} />}
                </>
            );
        case 'logs':
            return <Logs {...props} locked={rollingBack} />;
        case 'environment':
            return (
                <EnvironmentPanel
                    remoteDatabase={page.database_choice === 'server'}
                    backedUp={page.database_choice === 'local' || page.database_choice === 'server'}
                    site={site}
                    keys={page.env_keys ?? []}
                    plain={page.env_plain}
                    nextBuild={page.env_next_build}
                    leftOut={page.env_left_out}
                    storage={page.storage_connections ?? []}
                    can_manage={page.can_manage}
                />
            );
        case 'database':
            return <Database page={page} />;
        case 'redis':
            return <Redis {...props} />;
        case 'backups':
            return <Backups page={page} state={state} />;
        case 'queue':
            return <Queue {...props} />;
        case 'php':
            return (
                php && (
                    <PhpPanel
                        key={site.id}
                        site={site}
                        php={php}
                        values={page.php_values}
                        extensions={page.php_extensions}
                        canManage={canManage}
                        onDirty={onDirty}
                    />
                )
            );
        case 'protection':
            return <ProtectionPanel key={site.id} site={site} protection={page.protection} canManage={canManage} />;
        case 'build':
            return (
                <BuildPanel
                    key={site.id}
                    site={site}
                    build={page.build}
                    canManage={canManage}
                    canDeploy={canDeploy}
                    onDirty={onDirty}
                />
            );
        case 'settings':
            return <SettingsPanel page={page} state={state} canManage={canManage} onDirty={onDirty} />;
    }
}
