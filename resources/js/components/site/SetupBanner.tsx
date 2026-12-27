import { RestartDatabaseButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { OutputText } from '@/components/deploy/OutputText';
import { FormAlert } from '@/components/FormAlert';
import { partName } from '@/components/icons/Chips';
import { OutputLines } from '@/components/OutputLines';
import { StepChecklist, type ChecklistItem } from '@/components/Steps';
import { hostKeyServer, isHostKeyMismatch } from '@/lib/hostKey';
import type { OutputLine, SiteDetail } from '@/types/models';
import type { SiteShowPageProps } from '@/types/pages';

interface SetupBannerProps {
    hasDatabase: boolean;
    /** The version of a Laravel PHP site, and what its installation says. */
    php?: string;
    output: OutputLine[];
    /** The database program that the site waits for, or that could not be installed. */
    installation?: SiteShowPageProps['setup_database'];
    stage?: string | null;
    status: 'pending' | 'running' | 'failed';
    error?: string | null;
    serverName?: string;
    serverId?: string;
    serverStatus?: SiteDetail['server_status'];
    /** The site already runs: this setup only brings new settings to the server. */
    update: boolean;
    busy: boolean;
    actionError?: string | null;
    onRetry: (restartHost?: string) => void;
    databaseHost: SiteShowPageProps['database_host'];
    canManage: boolean;
}

/** Where the site's units, web server file, timer and database are, until they are all on the server. */
export function SetupBanner({
    hasDatabase,
    php,
    output,
    installation,
    stage,
    status,
    error,
    serverName,
    serverId,
    serverStatus,
    update,
    busy,
    actionError,
    onRetry,
    databaseHost,
    canManage,
}: SetupBannerProps) {
    const failed = status === 'failed';
    const program = installation && `${partName(installation.kind)} ${installation.version}`;
    const installing = installation?.state === 'installing';
    const stages = [
        ...(program ? [['program', `Install ${program} on ${installation.server_name}`]] : []),
        ['connect', 'Connect to the server'],
        ...(php ? [['php', `Install PHP ${php}`]] : []),
        ['account', 'Prepare the site account'],
        ...(hasDatabase ? [['database', 'Prepare the database']] : []),
        ['files', 'Configure site files and services'],
        ['environment', 'Sync environment variables'],
    ];
    // The setup itself has not begun while its database program is not there.
    const active = program ? 0 : stages.findIndex(([key]) => key === stage);
    const items: ChecklistItem[] =
        active < 0 && status !== 'pending'
            ? [{ key: 'setup', label: 'Set up the site', state: status }]
            : stages.map(([key, label], i) => ({
                  key,
                  label,
                  state:
                      i < active
                          ? 'ok'
                          : i === active
                            ? installing
                                ? 'running'
                                : status
                            : failed
                              ? 'skipped'
                              : 'pending',
              }));
    const hostKey = failed && isHostKeyMismatch(error);
    const keyOf = hostKeyServer(error, { id: serverId, name: serverName }, databaseHost);
    const on = serverName ? ` on ${serverName}` : '';
    const server = serverName ?? 'the server';
    const waiting = installing
        ? {
              title: `Installing ${program} first`,
              text: 'Then the setup of this site goes on by itself. You can close this page.',
          }
        : serverStatus === 'ready' || serverStatus === undefined
          ? {
                title: 'The site setup is in the queue',
                text: 'It normally starts within seconds. If it stays here, the panel’s own worker (sokmo-worker) may not be running.',
            }
          : serverStatus === 'failed'
            ? {
                  title: `The setup of ${server} failed`,
                  text: 'Fix the server first. The site setup then starts by itself.',
                  link: true,
              }
            : serverStatus === 'waiting'
              ? {
                    title: `${server} is not connected yet`,
                    text: 'Connect the server first. The site setup then starts by itself.',
                    link: true,
                }
              : {
                    title: `Waiting for ${server}`,
                    text: 'The server is still being set up. The site setup then starts by itself.',
                    link: true,
                };
    return (
        <Card
            as="section"
            aria-labelledby="site-setup-title"
            tone={failed ? 'danger' : 'subtle'}
            className="flex items-start gap-3 px-4 py-3.5"
        >
            <div className="flex min-w-0 flex-1 flex-col gap-2" aria-live="polite">
                <h2 id="site-setup-title" className="text-answer">
                    {failed
                        ? update
                            ? 'The update on the server failed'
                            : 'The site setup failed'
                        : status === 'running'
                          ? update
                              ? `Updating the site${on}`
                              : `Setting the site up${on}`
                          : waiting.title}
                </h2>
                {status === 'pending' && <p className="text-ui text-fg-muted">{waiting.text}</p>}
                {status === 'pending' && waiting.link && serverId && (
                    <Button size="sm" variant="default" href={`/servers/${serverId}`} className="self-end">
                        Open the server
                    </Button>
                )}
                {(status !== 'pending' || installing) && <StepChecklist className="-mx-4" items={items} />}
                {installation && installation.log.length > 0 && (
                    <OutputLines lines={installation.log} live={installing} open />
                )}
                {installing && installation.error && <p className="text-ui text-fg-muted">{installation.error}</p>}
                {status !== 'pending' && output.length > 0 && (
                    <OutputLines lines={output} live={stage === 'php' && !failed} open={stage === 'php'} />
                )}
                {failed && error && (
                    <pre
                        tabIndex={0}
                        className="max-h-56 overflow-auto rounded-md border border-code-line bg-code px-3 py-2.5 font-mono text-xs leading-relaxed whitespace-pre-wrap text-code-fg [overflow-wrap:anywhere]"
                    >
                        <OutputText text={error} />
                    </pre>
                )}
                {status !== 'running' && databaseHost?.may_be_open && (
                    <p className="text-ui">
                        The database on {databaseHost.name} may still be open to this site. Retry the setup, or remove
                        the site to close it.
                    </p>
                )}
                {hostKey && (
                    <p className="text-sm font-medium">
                        Sokmo didn’t connect because {keyOf.name ?? 'the server'} showed a different SSH host key than
                        the one Sokmo trusted. Check the key on the server page before you retry.
                    </p>
                )}
                {failed && (
                    <div className="flex flex-col items-start gap-3 pt-1">
                        <FormAlert title="Couldn’t retry" messages={[actionError]} className="bg-panel" />
                        <div className="flex w-full flex-wrap justify-end gap-2">
                            {canManage && databaseHost?.restart_required ? (
                                <RestartDatabaseButton
                                    serverName={databaseHost.name}
                                    retry
                                    busy={busy}
                                    onConfirm={() => onRetry(databaseHost.id)}
                                />
                            ) : canManage ? (
                                <Button
                                    icon="restart"
                                    variant={hostKey ? 'default' : 'primary'}
                                    onClick={() => onRetry()}
                                    loading={busy}
                                    loadingText="Retrying"
                                >
                                    Retry setup
                                </Button>
                            ) : (
                                <p className="text-xs text-fg-muted">An owner or admin can retry the setup.</p>
                            )}
                            {hostKey && keyOf.id && (
                                <Button href={`/servers/${keyOf.id}#host-key`} icon="firewall">
                                    Check the host key
                                </Button>
                            )}
                        </div>
                    </div>
                )}
            </div>
        </Card>
    );
}
