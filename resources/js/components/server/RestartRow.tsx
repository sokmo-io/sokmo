import type { ReactNode } from 'react';

import { RestartDatabaseButton } from '@/components/Actions';
import { OldNames, RestartOldFiles } from '@/components/ServerUpdates';
import { partName } from '@/components/icons/Chips';
import { StatusMark } from '@/components/StatusLed';
import { Unknown } from '@/components/Unknown';
import { formatDuration, formatNumber, plural, pluralWord } from '@/lib/format';
import { partsAreOld, partsNeedRestart, restartsNeeded } from '@/lib/serverRestarts';
import type { DatabaseKind, MetricsSnapshot } from '@/types/models';
import type { ServerShowPageProps } from '@/types/pages';

import { FixButton, type FixKind } from './FixDialog';

const quiet = 'block text-[12px] text-fg-muted [overflow-wrap:anywhere]';

function Line({ children, action }: { children: ReactNode; action?: ReactNode }) {
    return (
        <li className="flex min-h-9 flex-wrap items-center gap-x-3 gap-y-2 py-1.5">
            <div className="min-w-0 flex-[1_1_14rem] text-fg-muted [overflow-wrap:anywhere]">{children}</div>
            {action && <div className="ml-auto shrink-0">{action}</div>}
        </li>
    );
}

/** Everything that needs a restart, one line for each kind, with what restarts it. */
export function RestartRow({
    page,
    snapshot,
    onFix,
    database,
}: {
    page: ServerShowPageProps;
    snapshot?: MetricsSnapshot | null;
    /** Missing when the viewer can't act on the server. */
    onFix?: (kind: FixKind) => void;
    /** Restarts a database program. Missing when Sokmo or the viewer can't. */
    database?: { busy: boolean; restart: (kind: DatabaseKind) => void };
}) {
    const { server, sites, updates } = page;
    const restarts = restartsNeeded(page);
    const packages = snapshot?.reboot_required_packages ?? [];
    const running =
        typeof snapshot?.uptime_seconds === 'number' &&
        `Running for ${formatDuration(snapshot.uptime_seconds * 1000)}.`;
    const system = (updates?.old_files ?? []).filter((row) => row.kind === 'server').length;
    const olderPhp = restarts.phpSites.filter((row) => row.php).length;
    const services = restarts.services.map((row) => ({ ...row, name: row.name.replace(/\.service$/, '') }));
    const both = restarts.phpSites.length > 0 && services.length > 0;
    const reload = onFix && (
        <RestartOldFiles
            serverId={server.id}
            serverName={server.name}
            rows={[...restarts.phpSites, ...restarts.services]}
        >
            {both ? 'Restart both' : 'Restart'}
        </RestartOldFiles>
    );
    const waits = restarts.server === true || partsNeedRestart(restarts);
    const then =
        system > 0 && `${plural(system, 'system service')} ${pluralWord(system, 'uses', 'use')} the updates then too.`;

    return (
        <div className="flex flex-col gap-1 px-4 py-2 sm:flex-row sm:gap-4 sm:py-1.5">
            <dt className="lbl shrink-0 pt-1.5 sm:w-28 sm:pt-2.5">Needs a restart</dt>
            <dd className="min-w-0 flex-1 text-[13px]">
                {(restarts.server === true || partsAreOld(restarts)) && (
                    <p className="prose-width pt-1.5 text-pretty text-fg-muted sm:pt-2">
                        What was running during an update keeps the old version until it restarts.
                    </p>
                )}
                <ul className="flex flex-col divide-y divide-line-muted">
                    {restarts.server === null ? (
                        <Line>{server.unreachable_since ? 'Not known' : <Unknown label="Not measured" />}</Line>
                    ) : restarts.server ? (
                        <Line
                            action={
                                onFix && <FixButton onClick={() => onFix('restart')}>Get the restart command</FixButton>
                            }
                        >
                            <span className="inline-flex items-center gap-1.5 text-attention-fg">
                                <StatusMark tone="warn" pulse={false} />
                                The server
                            </span>
                            {packages.length > 0 && (
                                <>
                                    , for{' '}
                                    <span className="font-mono text-[11.5px]">{packages.slice(0, 3).join(', ')}</span>
                                    {packages.length > 3 && ` and ${formatNumber(packages.length - 3)} more`}
                                </>
                            )}
                            <span className={quiet}>
                                {[
                                    restarts.byItself && 'It restarts by itself at 03:30 server time.',
                                    !restarts.byItself &&
                                        sites.length > 0 &&
                                        `${plural(sites.length, 'site')} down for about 40\u00a0s.`,
                                    running,
                                    then,
                                ]
                                    .filter(Boolean)
                                    .join(' ')}
                            </span>
                        </Line>
                    ) : (
                        !waits && (
                            <Line>
                                Nothing{running && ` · ${running.replace('R', 'r').replace(/\.$/, '')}`}
                                {system > 0 && (
                                    <span className={quiet}>
                                        {plural(system, 'system service')} {pluralWord(system, 'uses', 'use')} the last
                                        updates after the next restart of the server.
                                    </span>
                                )}
                            </Line>
                        )
                    )}
                    {restarts.databases.map(({ kind, why }) => (
                        <Line
                            key={kind}
                            action={
                                database && (
                                    <RestartDatabaseButton
                                        kind={kind}
                                        serverName={server.name}
                                        busy={database.busy}
                                        onConfirm={() => database.restart(kind)}
                                    />
                                )
                            }
                        >
                            <span className="text-fg">{partName(kind)}</span>,{' '}
                            {why === 'settings' ? 'to use its new settings' : 'to use its last update'}
                            <span className={quiet}>Its sites lose their connections for a few seconds.</span>
                        </Line>
                    ))}
                    {restarts.phpSites.length > 0 && (
                        <Line action={reload}>
                            PHP sites: <OldNames rows={restarts.phpSites} />,{' '}
                            {olderPhp === restarts.phpSites.length ? 'to use the new PHP' : 'to use the last updates'}
                        </Line>
                    )}
                    {services.length > 0 && (
                        <Line action={!both && reload}>
                            Services: <OldNames rows={services} />, to use the last updates
                        </Line>
                    )}
                    {restarts.serviceCount > 0 && (
                        <Line
                            action={
                                onFix && (
                                    <FixButton onClick={() => onFix('services')}>Get the restart command</FixButton>
                                )
                            }
                        >
                            <span className="text-fg">{plural(restarts.serviceCount, 'service')}</span>, to use the last
                            updates
                        </Line>
                    )}
                    {restarts.sites.length > 0 && (
                        <Line>
                            Rust and Go sites: <OldNames rows={restarts.sites} />, to use the last updates
                            <span className={quiet}>A deploy or a restart of the site does it.</span>
                        </Line>
                    )}
                </ul>
            </dd>
        </div>
    );
}
