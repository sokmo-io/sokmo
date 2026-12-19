import { Link, router, useForm, usePage } from '@inertiajs/react';
import { CircleX, Clock } from 'lucide-react';
import { useRef, useState, type FormEvent } from 'react';

import { ConfirmButton } from '@/components/Actions';
import { StateLabel, StatusBadge } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { EmptyState } from '@/components/EmptyState';
import { Banner, FormAlert } from '@/components/FormAlert';
import { Icon } from '@/components/Icon';
import { PageHeader } from '@/components/PageHeader';
import { Spinner } from '@/components/Spinner';
import { Pulse } from '@/components/Pulse';
import { SiteSettingsFields, type SiteSettingsValue } from '@/components/SiteSettingsFields';
import { StatusLed } from '@/components/StatusLed';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { useLivePoll } from '@/hooks/useLivePoll';
import { formatDuration, plural, shortSha, timeAgo } from '@/lib/format';
import { isHostKeyMismatch } from '@/lib/hostKey';
import { deploymentStatus, lookFor, runtimeLabel, siteStatus, type IconName } from '@/lib/oyen';
import type { Daemon, DeploymentTrigger, RestartableDaemon, SiteDetail } from '@/types/models';
import type { SiteShowPageProps } from '@/types/pages';

const triggerLook: Record<DeploymentTrigger, { icon: IconName; label: string }> = {
    push: { icon: 'deploy', label: 'push' },
    manual: { icon: 'team', label: 'by hand' },
    mcp: { icon: 'agent', label: 'over MCP' },
};

function daemonLed(daemon: Daemon) {
    const status = daemon.status.toLowerCase();
    if (status === 'active' || status === 'running') {
        return 'ok' as const;
    }
    if (status === 'activating' || status === 'reloading' || status === 'deactivating') {
        return 'busy' as const;
    }
    if (status === 'failed') {
        return 'fail' as const;
    }
    return 'idle' as const;
}

const daemonLabel: Record<Daemon['kind'], string> = {
    web: 'Web server',
    worker: 'Queue worker',
    scheduler: 'Scheduler (cron)',
};

/** Errors the deploy and rollback actions can come back with. */
const actionErrorKeys = ['deploy', 'sha', 'release_id'] as const;

const restartable = (kind: Daemon['kind']): kind is RestartableDaemon => kind === 'web' || kind === 'worker';

/** Inline code in running text. */
const code = 'rounded-sm bg-hover px-1 py-px font-mono text-[12px] text-fg';

/** `shop-example-com-worker@.service` → `…-worker@1.service` up to `@count`. */
function workerInstances(unit: string, count: number): string[] {
    return unit.includes('@.') ? Array.from({ length: count }, (_, i) => unit.replace('@.', `@${i + 1}.`)) : [unit];
}

export default function SitesShow({
    site,
    deployments,
    daemons,
    pulse,
    releases_kept,
    can_manage,
    can_deploy,
}: SiteShowPageProps) {
    // Missing means allowed: older backends don't send them.
    const canManage = can_manage !== false;
    const canDeploy = can_deploy !== false;
    const pageErrors = usePage().props.errors as Record<string, string | undefined> | undefined;
    const [busy, setBusy] = useState<'deploy' | 'rollback' | null>(null);
    const [actionErrors, setActionErrors] = useState<Record<string, string | undefined>>({});
    const [settingUp, setSettingUp] = useState(false);
    const [setupError, setSetupError] = useState<string | null>(null);
    const [restarting, setRestarting] = useState<RestartableDaemon | null>(null);
    const [restartError, setRestartError] = useState<string | null>(null);
    const deploying =
        site.status === 'deploying' || deployments.some((d) => d.status === 'running' || d.status === 'queued');
    const setupStatus = site.setup_status ?? 'ok';
    const setupBusy = setupStatus === 'running' || setupStatus === 'pending';

    useLivePoll(deploying || setupBusy, 3000, ['site', 'deployments', 'daemons', 'pulse']);

    function runSetup() {
        router.post(
            `/sites/${site.id}/setup`,
            {},
            {
                preserveScroll: true,
                onStart: () => {
                    setSettingUp(true);
                    setSetupError(null);
                },
                onError: (errors) => setSetupError(Object.values(errors)[0] ?? 'Oyen couldn’t start the setup.'),
                onFinish: () => setSettingUp(false),
            },
        );
    }

    function restart(daemon: RestartableDaemon) {
        router.post(
            `/sites/${site.id}/restart`,
            { daemon },
            {
                preserveScroll: true,
                onStart: () => {
                    setRestarting(daemon);
                    setRestartError(null);
                },
                onError: (errors) =>
                    setRestartError(errors.daemon ?? Object.values(errors)[0] ?? 'Oyen couldn’t restart it.'),
                onFinish: () => setRestarting(null),
            },
        );
    }

    function post(action: 'deploy' | 'rollback') {
        router.post(
            `/sites/${site.id}/${action}`,
            {},
            {
                preserveScroll: true,
                onStart: () => {
                    setBusy(action);
                    setActionErrors({});
                },
                onError: (errors) => setActionErrors(errors),
                onFinish: () => setBusy(null),
            },
        );
    }

    const actionMessages = actionErrorKeys.map((key) => actionErrors[key] ?? pageErrors?.[key]);

    const meta = [
        runtimeLabel[site.runtime] ?? site.runtime,
        site.repository && `${site.repository}${site.branch ? `@${site.branch}` : ''}`,
        site.port && `port ${site.port}`,
    ].filter(Boolean);

    const siteLook = lookFor(siteStatus, site.status);

    return (
        <>
            <PageHeader
                crumbs={[{ label: 'Sites', href: '/sites' }, { label: site.domain }]}
                title={site.domain}
                badge={<StateLabel look={siteLook} size="sm" />}
                description={
                    <span className="flex flex-wrap items-center gap-x-3 gap-y-1">
                        <span className="font-mono text-[13px]">
                            {[...meta, site.release_sha && shortSha(site.release_sha)].filter(Boolean).join(' · ')}
                        </span>
                        {site.server_name && (
                            <span className="inline-flex items-center gap-1">
                                <Icon name="server" size={14} />
                                {site.server_id ? (
                                    <Link
                                        href={`/servers/${site.server_id}`}
                                        className="font-medium text-fg hover:text-accent-fg hover:underline"
                                    >
                                        {site.server_name}
                                    </Link>
                                ) : (
                                    <span className="font-medium text-fg">{site.server_name}</span>
                                )}
                            </span>
                        )}
                    </span>
                }
                actionsClassName="max-sm:grid max-sm:w-full max-sm:grid-cols-2"
                actions={
                    <>
                        <Button href={`/sites/${site.id}/environment`} variant="default" icon="env">
                            Environment
                        </Button>
                        {canDeploy && (
                            <>
                                <ConfirmButton
                                    icon="rollback"
                                    question={`Roll ${site.domain} back?`}
                                    description={
                                        <>
                                            Oyen points <code className={code}>current</code> at the release before{' '}
                                            {site.release_sha ? shortSha(site.release_sha) : 'this one'} and restarts
                                            the processes. Migrations stay as they are. You can deploy again any time.
                                        </>
                                    }
                                    confirmLabel="Roll back"
                                    busyLabel="Rolling back…"
                                    onConfirm={() => post('rollback')}
                                    busy={busy === 'rollback'}
                                    disabled={deploying || (busy !== null && busy !== 'rollback')}
                                >
                                    Roll back
                                </ConfirmButton>
                                <Button
                                    icon="deploy"
                                    onClick={() => post('deploy')}
                                    loading={busy === 'deploy' || deploying}
                                    loadingText="Deploying…"
                                    disabled={busy !== null}
                                    className="max-sm:order-first max-sm:col-span-2"
                                >
                                    Deploy now
                                </Button>
                            </>
                        )}
                    </>
                }
            />

            {!canDeploy && (
                <Banner tone="info">
                    You can look around, but your role can’t deploy, roll back or restart this site. Ask an owner or
                    admin for deploy rights.
                </Banner>
            )}

            <FormAlert title="Oyen couldn’t do that" messages={actionMessages} />

            {setupStatus !== 'ok' && (
                <SetupBanner
                    status={setupStatus}
                    error={site.setup_error}
                    serverName={site.server_name}
                    serverId={site.server_id}
                    busy={settingUp}
                    actionError={setupError ?? pageErrors?.setup}
                    onRetry={runSetup}
                    canManage={canManage}
                />
            )}

            <div className="grid grid-cols-1 items-start gap-6 xl:grid-cols-[minmax(0,1fr)_340px]">
                <div className="flex min-w-0 flex-col gap-6">
                    <Card as="section" aria-labelledby="pulse-title">
                        <CardHeader
                            id="pulse-title"
                            title="Health"
                            actions={
                                <span className="text-xs text-fg-muted">
                                    Oyen checks <code className={code}>{site.health_path ?? '/up'}</code>
                                </span>
                            }
                        />
                        <Pulse checks={pulse} className="px-4 py-3" />
                    </Card>

                    <section aria-labelledby="deploys-title">
                        {deployments.length === 0 ? (
                            <>
                                <h2 id="deploys-title" className="sr-only">
                                    Deploys
                                </h2>
                                <EmptyState
                                    scene="deploying"
                                    title="Nothing shipped yet"
                                    level="h3"
                                    action={
                                        canDeploy && (
                                            <Button
                                                icon="deploy"
                                                onClick={() => post('deploy')}
                                                loading={busy === 'deploy' || deploying}
                                                loadingText="Deploying…"
                                            >
                                                Deploy now
                                            </Button>
                                        )
                                    }
                                >
                                    Push to <code className={code}>{site.branch ?? 'your branch'}</code> and the GitHub
                                    App starts a deploy
                                    {canDeploy ? ', or press Deploy now to ship the latest build.' : '.'}
                                </EmptyState>
                            </>
                        ) : (
                            <Card>
                                <CardHeader
                                    id="deploys-title"
                                    title="Deploys"
                                    actions={
                                        typeof releases_kept === 'number' && releases_kept > 0 ? (
                                            <span className="text-xs text-fg-muted">
                                                Keeps the last {plural(releases_kept, 'release')}
                                            </span>
                                        ) : undefined
                                    }
                                />
                                <ul className="divide-y divide-line-muted">
                                    {deployments.map((deployment) => {
                                        const look = lookFor(deploymentStatus, deployment.status);
                                        const trigger = triggerLook[deployment.trigger] ?? {
                                            icon: 'deploy',
                                            label: deployment.trigger,
                                        };
                                        return (
                                            <li key={deployment.id}>
                                                <Link
                                                    href={`/deployments/${deployment.id}`}
                                                    className="focus-inset flex items-center gap-3 px-4 py-2.5 transition-colors duration-100 last:rounded-b-md hover:bg-subtle"
                                                >
                                                    <span className="flex min-w-0 flex-auto flex-col gap-0.5">
                                                        <span className="truncate text-sm font-medium text-fg">
                                                            {deployment.message}
                                                        </span>
                                                        <span className="flex min-w-0 flex-wrap items-center gap-x-1.5 text-xs text-fg-muted">
                                                            <span className="font-mono text-fg">
                                                                {shortSha(deployment.sha)}
                                                            </span>
                                                            <span aria-hidden="true">·</span>
                                                            <Icon name={trigger.icon} size={12} />
                                                            <span className="min-w-0 truncate">
                                                                {deployment.actor}, {trigger.label}
                                                            </span>
                                                            <span aria-hidden="true">·</span>
                                                            <time dateTime={deployment.created_at}>
                                                                {timeAgo(deployment.created_at)}
                                                            </time>
                                                            {deployment.duration_ms !== null &&
                                                                deployment.duration_ms !== undefined && (
                                                                    <>
                                                                        <span aria-hidden="true">·</span>
                                                                        <span className="nums">
                                                                            {formatDuration(deployment.duration_ms)}
                                                                        </span>
                                                                    </>
                                                                )}
                                                        </span>
                                                    </span>
                                                    <StatusBadge look={look} className="shrink-0" />
                                                </Link>
                                            </li>
                                        );
                                    })}
                                </ul>
                            </Card>
                        )}
                    </section>

                    <SiteSettingsCard
                        site={site}
                        canManage={canManage}
                        workerUnit={daemons.find((daemon) => daemon.kind === 'worker')?.unit_name}
                    />
                </div>

                <Card as="section" aria-labelledby="daemons-title" className="flex flex-col">
                    <CardHeader id="daemons-title" title="Processes" />
                    {daemons.length === 0 ? (
                        <p className="px-4 py-4 text-sm text-fg-muted">The processes start on the first deploy.</p>
                    ) : (
                        <ul className="flex flex-col divide-y divide-line-muted">
                            {daemons.map((daemon) => (
                                <li key={daemon.unit_name} className="flex flex-col gap-2 px-4 py-3">
                                    <div className="flex items-center gap-2.5">
                                        <StatusLed state={daemonLed(daemon)} label={daemon.status} />
                                        <span className="flex min-w-0 flex-auto flex-col gap-0.5">
                                            <span className="text-sm font-medium">
                                                {daemonLabel[daemon.kind] ?? daemon.kind}
                                                {daemon.kind === 'worker' && (site.workers ?? 1) > 1 && (
                                                    <span className="nums ml-1.5 text-xs font-normal text-fg-muted">
                                                        ×{site.workers}
                                                    </span>
                                                )}
                                            </span>
                                            <span
                                                className="truncate font-mono text-xs text-fg-muted"
                                                title={daemon.unit_name}
                                            >
                                                {daemon.unit_name}
                                            </span>
                                        </span>
                                        <span className="shrink-0 text-xs text-fg-muted">{daemon.status}</span>
                                    </div>
                                    {daemon.kind === 'worker' && <WorkerDetail daemon={daemon} site={site} />}
                                    {canDeploy && restartable(daemon.kind) && (
                                        <ConfirmButton
                                            question={`Restart the ${(daemonLabel[daemon.kind] ?? daemon.kind).toLowerCase()}?`}
                                            description={
                                                <>
                                                    Oyen restarts <code className={code}>{daemon.unit_name}</code>, so
                                                    it reads the shared .env again.{' '}
                                                    {daemon.kind === 'web'
                                                        ? 'Requests that arrive in the second it takes may fail.'
                                                        : 'A job that is running now stops and goes back on the queue.'}
                                                </>
                                            }
                                            confirmLabel="Restart"
                                            busyLabel="Restarting…"
                                            icon="rollback"
                                            onConfirm={() => restart(daemon.kind as RestartableDaemon)}
                                            busy={restarting === daemon.kind}
                                            disabled={
                                                setupStatus !== 'ok' ||
                                                (restarting !== null && restarting !== daemon.kind)
                                            }
                                            srLabel={daemon.unit_name}
                                            className="self-start"
                                        >
                                            Restart
                                        </ConfirmButton>
                                    )}
                                </li>
                            ))}
                        </ul>
                    )}
                    {(setupStatus !== 'ok' && daemons.length > 0 && canDeploy) || restartError || pageErrors?.daemon ? (
                        <div className="flex flex-col gap-2 border-t border-line-muted px-4 py-3">
                            {setupStatus !== 'ok' && daemons.length > 0 && canDeploy && (
                                <p className="text-xs text-fg-muted">Restart works once the site setup is done.</p>
                            )}
                            <FormAlert title="Restart failed" messages={[restartError, pageErrors?.daemon]} />
                        </div>
                    ) : null}
                    {setupStatus === 'ok' && canManage && (
                        <div className="flex flex-col gap-2 rounded-b-md border-t border-line-muted bg-subtle px-4 py-3">
                            <p className="text-xs leading-normal text-fg-muted">
                                Changed the port, binary or health path? Write the units and Caddy block again.
                            </p>
                            <FormAlert messages={[setupError, pageErrors?.setup]} />
                            <Button
                                variant="default"
                                size="sm"
                                icon="settings"
                                onClick={runSetup}
                                loading={settingUp}
                                loadingText="Starting…"
                                className="self-start"
                            >
                                Run setup again
                            </Button>
                        </div>
                    )}
                </Card>
            </div>
        </>
    );
}

/** The worker's instances and the queues they take jobs from. */
function WorkerDetail({ daemon, site }: { daemon: Daemon; site: SiteDetail }) {
    const instances = workerInstances(daemon.unit_name, site.workers ?? 1);
    const queues = site.queues ?? [];
    return (
        <div className="flex flex-col gap-1.5 pl-[18px] text-xs text-fg-muted">
            {instances.length > 1 && (
                <ul aria-label="Worker instances" className="flex flex-wrap gap-1.5">
                    {instances.map((unit) => (
                        <li
                            key={unit}
                            title={unit}
                            className="rounded-sm border border-line px-1.5 py-px font-mono text-[11px]"
                        >
                            <span aria-hidden="true">@{unit.split('@')[1]?.replace('.service', '')}</span>
                            <span className="sr-only">{unit}</span>
                        </li>
                    ))}
                </ul>
            )}
            <p>
                {queues.length === 0 ? (
                    'Takes jobs from the default queue.'
                ) : (
                    <>
                        Queues, first to last:{' '}
                        <span className="font-mono text-fg [overflow-wrap:anywhere]">{queues.join(' → ')}</span>
                    </>
                )}
            </p>
        </div>
    );
}

/** Aliases, the www redirect, workers and queues, saved with PUT /sites/{site}. */
function SiteSettingsCard({
    site,
    workerUnit,
    canManage,
}: {
    site: SiteDetail;
    workerUnit?: string;
    canManage: boolean;
}) {
    const initial: SiteSettingsValue = {
        aliases: site.aliases ?? [],
        www_redirect: site.www_redirect ?? false,
        workers: site.workers ?? 1,
        queues: site.queues ?? [],
    };
    const form = useForm<SiteSettingsValue>(initial);
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const errors = form.errors as Record<string, string | undefined>;

    function change(next: SiteSettingsValue) {
        // A field the user changes loses its old server errors, including `aliases.3`.
        const changed = (Object.keys(next) as Array<keyof SiteSettingsValue>).filter(
            (key) => JSON.stringify(next[key]) !== JSON.stringify(form.data[key]),
        );
        const stale = Object.keys(errors).filter((key) =>
            changed.some((field) => key === field || key.startsWith(`${field}.`)),
        );
        if (stale.length > 0) {
            form.clearErrors(...(stale as Array<keyof SiteSettingsValue>));
        }
        form.setData(next);
    }

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        form.put(`/sites/${site.id}`, {
            preserveScroll: true,
            onSuccess: () => form.setDefaults(),
            onError: focusError,
        });
    }

    return (
        <Card as="section" aria-labelledby="site-settings-title">
            <CardHeader
                id="site-settings-title"
                title="Domains and workers"
                description="Aliases, the www redirect, queue workers and their queues."
            />
            <form ref={formRef} onSubmit={submit} noValidate className="flex flex-col">
                <fieldset disabled={!canManage} className="flex min-w-0 flex-col gap-6 p-4">
                    <legend className="sr-only">Domains and workers</legend>
                    <SiteSettingsFields
                        domain={site.domain}
                        value={form.data}
                        onChange={change}
                        errors={errors}
                        disabled={form.processing || !canManage}
                        workerUnit={workerUnit}
                    />
                </fieldset>
                {canManage ? (
                    <div className="flex flex-wrap items-center gap-x-4 gap-y-3 rounded-b-md border-t border-line-muted bg-subtle px-4 py-3">
                        <p className="min-w-0 flex-[1_1_240px] text-xs text-fg-muted">
                            Saving rewrites the Caddy block and the worker units on {site.server_name ?? 'the server'}.
                        </p>
                        <div className="flex flex-wrap gap-2">
                            {form.isDirty && !form.processing && (
                                <Button
                                    variant="default"
                                    onClick={() => {
                                        form.reset();
                                        form.clearErrors();
                                    }}
                                >
                                    Discard
                                </Button>
                            )}
                            <Button
                                type="submit"
                                loading={form.processing}
                                loadingText="Saving…"
                                disabled={!form.isDirty}
                            >
                                Save changes
                            </Button>
                        </div>
                    </div>
                ) : (
                    <p className="rounded-b-md border-t border-line-muted bg-subtle px-4 py-3 text-xs text-fg-muted">
                        Only owners and admins can change these settings.
                    </p>
                )}
            </form>
        </Card>
    );
}

interface SetupBannerProps {
    status: 'pending' | 'running' | 'failed';
    error?: string | null;
    serverName?: string;
    serverId?: number;
    busy: boolean;
    actionError?: string | null;
    onRetry: () => void;
    canManage: boolean;
}

/** Where the site's units, Caddy block, cron and database are, until they are all on the server. */
function SetupBanner({ status, error, serverName, serverId, busy, actionError, onRetry, canManage }: SetupBannerProps) {
    const failed = status === 'failed';
    const hostKey = failed && isHostKeyMismatch(error);
    const on = serverName ? ` on ${serverName}` : '';
    return (
        <Card
            as="section"
            aria-labelledby="site-setup-title"
            tone={failed ? 'danger' : 'attention'}
            className="flex items-start gap-3 px-4 py-3.5"
        >
            <span className="mt-0.5 shrink-0">
                {failed ? (
                    <CircleX size={16} strokeWidth={2} aria-hidden="true" className="text-danger-fg" />
                ) : status === 'running' ? (
                    <Spinner size={16} className="text-attention-fg" />
                ) : (
                    <Clock size={16} strokeWidth={2} aria-hidden="true" className="text-attention-fg" />
                )}
            </span>
            <div className="flex min-w-0 flex-1 flex-col gap-2" aria-live="polite">
                <h2 id="site-setup-title" className="text-sm font-semibold">
                    {failed
                        ? 'The site setup failed'
                        : status === 'running'
                          ? `Setting the site up${on}`
                          : 'The site setup is waiting'}
                </h2>
                <p className="text-sm text-fg">
                    {failed
                        ? 'Oyen couldn’t put the systemd units, Caddy block, cron entry or database on the server. Fix the cause, then retry.'
                        : status === 'running'
                          ? 'Writing the systemd units, the Caddy block, the cron entry and the database. Deploys work once this is done.'
                          : `It starts as soon as the server${on} is ready. Deploys work once it is done.`}
                </p>
                {failed && error && (
                    <pre
                        tabIndex={0}
                        className="max-h-56 overflow-auto rounded-md border border-code-line bg-code px-3 py-2.5 font-mono text-xs leading-relaxed whitespace-pre-wrap text-code-fg [overflow-wrap:anywhere]"
                    >
                        {error}
                    </pre>
                )}
                {hostKey && (
                    <p className="text-sm font-medium">
                        Oyen didn’t connect because {serverName ?? 'the server'} showed a different SSH host key than
                        the one Sokmo trusted. Check the key on the server page before you retry.
                    </p>
                )}
                {failed && (
                    <div className="flex flex-col items-start gap-3 pt-1">
                        <FormAlert title="Oyen couldn’t retry" messages={[actionError]} className="bg-canvas" />
                        <div className="flex flex-wrap gap-2">
                            {hostKey && serverId && (
                                <Button href={`/servers/${serverId}#host-key`} icon="firewall">
                                    Check the host key
                                </Button>
                            )}
                            {canManage ? (
                                <Button
                                    icon="rollback"
                                    variant={hostKey ? 'default' : 'primary'}
                                    onClick={onRetry}
                                    loading={busy}
                                    loadingText="Retrying…"
                                >
                                    Retry setup
                                </Button>
                            ) : (
                                <p className="text-xs text-fg-muted">An owner or admin can retry the setup.</p>
                            )}
                        </div>
                    </div>
                )}
            </div>
        </Card>
    );
}
