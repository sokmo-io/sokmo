import type { ReactNode } from 'react';

import { ConfirmButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { FormAlert } from '@/components/FormAlert';
import { Ident } from '@/components/Ident';
import { SettingRow } from '@/components/PhoneRows';
import { WorkerDetail } from '@/components/queue/Workers';
import { StatusMark } from '@/components/StatusLed';
import { Time } from '@/components/Time';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import type { Readiness } from '@/lib/siteReadiness';
import { lookFor, processStatus, type StatusLook } from '@/lib/status';
import type { Daemon, RestartableDaemon, SiteDetail } from '@/types/models';
import type { SiteQueue, SiteShowPageProps } from '@/types/pages';
import type { SiteRestart } from './restart';
import type { SiteSetup } from './useSiteSetup';

function daemonLook(daemon: Daemon): StatusLook {
    // The timer can be active while the runs it should start never happen.
    if (daemon.stopped_at) return { label: 'Not running', tone: 'bad', icon: 'badge-failed' };
    // Nobody checks a process that only a newer version knows, so its saved status can be old.
    if (daemon.kind === 'unknown' || daemon.status === 'unknown') return processStatus.unknown;
    return lookFor(processStatus, daemon.status.toLowerCase());
}

const daemonLabel: Record<Daemon['kind'], string> = {
    web: 'Web server',
    worker: 'Queue worker',
    scheduler: 'Scheduler (timer)',
    unknown: 'Unknown',
};

/** One worker is Horizon, and it looks after the others. */
const labelOf = ({ kind }: Daemon, site: SiteDetail) =>
    kind === 'worker' && site.horizon ? 'Horizon' : (daemonLabel[kind] ?? kind);

const countOf = ({ kind }: Daemon, { horizon, workers }: SiteDetail) =>
    kind === 'worker' && !horizon && (workers ?? 1) > 1 ? `×${workers}` : null;

/** When `schedule:run` last ran, as the last server check saw it. */
function SchedulerDetail({ daemon, onOpenLog }: { daemon: Daemon; onOpenLog: () => void }) {
    const lastRun = daemon.last_run_at;
    return (
        <p className="pl-[18px] text-xs leading-normal text-fg-muted">
            {daemon.stopped_at ? (
                <>
                    Scheduled tasks are not running.{' '}
                    {lastRun ? <Time at={lastRun} prefix="Last run " focusable /> : 'No run seen yet'}.
                </>
            ) : lastRun ? (
                <>
                    <Time at={lastRun} prefix="Last seen running " focusable />. Checked every 5 minutes.
                </>
            ) : (
                'Waiting for the first run. Checked every 5 minutes.'
            )}
            {daemon.last_run_failed && ' That run failed.'}
            {(daemon.stopped_at || daemon.last_run_failed) && (
                <>
                    {' '}
                    <button
                        type="button"
                        onClick={onOpenLog}
                        className="tap-compact rounded-sm text-accent-fg hover:underline"
                    >
                        Open the log
                    </button>
                </>
            )}
        </p>
    );
}

/** A process on a phone: whether it runs, and the rest of it in a sheet. */
function ProcessRow({
    daemon,
    site,
    queue,
    restart,
    onOpenLog,
}: {
    daemon: Daemon;
    site: SiteDetail;
    queue: SiteQueue;
    restart: ReactNode;
    onOpenLog: () => void;
}) {
    const { label, tone } = daemonLook(daemon);
    return (
        <li>
            <SettingRow
                mark={<StatusMark tone={tone} />}
                name={[labelOf(daemon, site), countOf(daemon, site)].filter(Boolean).join(' ')}
                value={label}
                bad={tone === 'bad'}
                about={
                    <span className="inline-flex items-center gap-1.5">
                        <StatusMark tone={tone} />
                        {label}
                        {daemon.kind === 'web' && site.port ? ` on port ${site.port}` : ''}
                    </span>
                }
            >
                <Ident kind="unit" value={daemon.unit_name} showCopy className="text-[12.5px] text-fg-2" />
                {daemon.kind === 'worker' && (
                    <div className="-ml-[18px]">
                        <WorkerDetail daemon={daemon} site={site} queue={queue} />
                    </div>
                )}
                {daemon.kind === 'scheduler' && (daemon.checked_at || daemon.stopped_at) && (
                    <div className="-ml-[18px]">
                        <SchedulerDetail daemon={daemon} onOpenLog={onOpenLog} />
                    </div>
                )}
                {restart && <div className="flex justify-end">{restart}</div>}
            </SettingRow>
        </li>
    );
}

const restartable = (kind: Daemon['kind']): kind is RestartableDaemon => kind === 'web' || kind === 'worker';

function RestartProcess({
    daemon,
    restart,
    locked,
    className,
}: {
    daemon: Daemon;
    restart: SiteRestart;
    locked: boolean;
    className?: string;
}) {
    const { kind } = daemon;
    if (!restartable(kind)) return null;
    return (
        <ConfirmButton
            question={`Restart the ${(daemonLabel[kind] ?? kind).toLowerCase()}?`}
            description={
                <>
                    Sokmo restarts{' '}
                    <code className="rounded-sm bg-hover px-1 py-px font-mono text-meta text-fg">
                        {daemon.unit_name}
                    </code>
                    , so it reads the shared .env again.{' '}
                    {kind === 'web'
                        ? 'Requests that arrive in the second it takes may fail.'
                        : 'A job that is running now stops and goes back on the queue.'}
                </>
            }
            confirmLabel="Restart"
            busyLabel="Restarting"
            icon="restart"
            onConfirm={() => restart.run(kind)}
            busy={restart.running === kind}
            disabled={locked || (restart.running !== null && restart.running !== kind)}
            srLabel={daemon.unit_name}
            className={className}
        >
            Restart
        </ConfirmButton>
    );
}

/** A process on a wider screen, with everything in its line. */
function ProcessLine({
    daemon,
    site,
    queue,
    restart,
    onOpenLog,
}: {
    daemon: Daemon;
    site: SiteDetail;
    queue: SiteQueue;
    restart: ReactNode;
    onOpenLog: () => void;
}) {
    return (
        <li className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-3 gap-y-2 rounded-md px-2 py-[9px] transition-colors duration-[120ms] hover:bg-hover">
            <div className="col-start-1 flex min-w-0 items-center gap-2.5">
                <StatusMark tone={daemonLook(daemon).tone} label={daemonLook(daemon).label} />
                <span className="flex min-w-0 flex-auto flex-col gap-0.5">
                    <span className="text-[13px] font-medium">
                        {labelOf(daemon, site)}
                        {daemon.kind === 'web' && site.port && (
                            <span className="ml-1.5 text-[12px] font-normal text-fg-muted">port {site.port}</span>
                        )}
                        {countOf(daemon, site) && (
                            <span className="nums ml-1.5 text-[11.5px] font-normal text-fg-muted">
                                {countOf(daemon, site)}
                            </span>
                        )}
                    </span>
                    <Ident kind="unit" value={daemon.unit_name} className="font-mono text-[10.5px] text-fg-subtle" />
                </span>
                <span
                    className={cn(
                        'shrink-0 text-[12px]',
                        daemonLook(daemon).tone === 'bad' ? 'font-medium text-danger-fg' : 'text-fg-muted',
                    )}
                >
                    {daemonLook(daemon).label}
                </span>
            </div>
            {daemon.kind === 'worker' && (
                <div className="col-start-1">
                    <WorkerDetail daemon={daemon} site={site} queue={queue} />
                </div>
            )}
            {daemon.kind === 'scheduler' && (daemon.checked_at || daemon.stopped_at) && (
                <div className="col-span-2">
                    <SchedulerDetail daemon={daemon} onOpenLog={onOpenLog} />
                </div>
            )}
            {restart}
        </li>
    );
}

/** What runs for a site, and the setup that puts it there. */
export function Processes({
    site,
    daemons,
    queue,
    state,
    setup,
    restart,
    canManage,
    canDeploy,
    errors,
    onOpenLog,
}: Pick<SiteShowPageProps, 'site' | 'daemons'> & {
    queue: SiteQueue;
    state: Readiness;
    setup: SiteSetup;
    restart: SiteRestart;
    canManage: boolean;
    canDeploy: boolean;
    errors?: Record<string, string | undefined>;
    /** Opens the log of the scheduler. */
    onOpenLog: () => void;
}) {
    const roomy = useRoomy();
    const ready = state.setupDone;
    const waits = !ready && daemons.length > 0 && canDeploy;
    const running = daemons.filter((daemon) => daemonLook(daemon).tone === 'ok').length;
    const Process = roomy ? ProcessLine : ProcessRow;
    const setupAgain = (
        <>
            <FormAlert messages={[setup.error, errors?.setup]} />
            <Button
                variant="default"
                size="sm"
                icon="settings"
                onClick={() => setup.run()}
                loading={setup.starting}
                loadingText="Starting"
                className="self-end"
            >
                Run setup again
            </Button>
        </>
    );
    return (
        <Card as="section" aria-labelledby="daemons-title" className="flex flex-col">
            <CardHeader
                id="daemons-title"
                title="Processes"
                icon="worker"
                beside
                description={daemons.length > 0 ? `${running} running` : undefined}
            />
            {daemons.length === 0 ? (
                <p className="mx-4 mb-4 rounded-md border border-dashed border-line-strong/70 px-3 py-3 text-[12px] text-fg-subtle">
                    The processes start on the first deploy.
                </p>
            ) : (
                <ul className={roomy ? 'flex flex-col px-2 pb-2' : 'divide-y divide-line-muted'}>
                    {daemons.map((daemon) => (
                        <Process
                            key={daemon.unit_name}
                            daemon={daemon}
                            site={site}
                            queue={queue}
                            restart={
                                canDeploy &&
                                restartable(daemon.kind) && (
                                    <RestartProcess
                                        daemon={daemon}
                                        restart={restart}
                                        locked={state.environmentPending || !ready}
                                        className={
                                            roomy
                                                ? 'col-start-2 row-start-1 h-[26px] px-2 text-[12px] pointer-coarse:h-9'
                                                : undefined
                                        }
                                    />
                                )
                            }
                            onOpenLog={onOpenLog}
                        />
                    ))}
                </ul>
            )}
            {(waits || restart.error || errors?.daemon) && (
                <div className="flex flex-col gap-2 border-t border-line-muted px-4 py-3">
                    {waits && <p className="text-xs text-fg-muted">Restart works once the site setup is done.</p>}
                    <FormAlert title="Restart failed" messages={[restart.error, errors?.daemon]} />
                </div>
            )}
            {ready && canManage && !roomy && (
                <div className="border-t border-line-muted">
                    <SettingRow
                        name="Run setup again"
                        about="Reapply the current service units and web server configuration."
                    >
                        {setupAgain}
                    </SettingRow>
                </div>
            )}
            {ready && canManage && roomy && (
                <div className="flex flex-col gap-2 border-t border-line-muted px-4 py-3">
                    <p className="text-xs leading-normal text-fg-muted">
                        Reapply the current service units and web server configuration.
                    </p>
                    {setupAgain}
                </div>
            )}
        </Card>
    );
}
