import { StatusChip } from '@/components/SettingsNav';
import { Checkbox } from '@/components/Checkbox';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { FormLayout, Context } from '@/layouts/FormLayout';
import { ActionBar } from '@/components/ActionBar';
import { Field, Select, TextInput } from '@/components/Field';
import { router, useHttp, usePage, useForm, Link } from '@inertiajs/react';
import { commandFor, handoff, type InstallCommand } from '@/lib/installCommand';
import { useRef, useEffect, useState, type ComponentProps, type FormEvent, type ReactNode } from 'react';

import { ConfirmButton, CopyButton, RestartPostgresButton } from '@/components/Actions';
import { Badge, StateLabel, StatusPill } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import {
    CellGrid,
    RangeControl,
    LineChart,
    Roll,
    TableToggle,
    type LinePoint,
    type LineTone,
} from '@/components/charts';
import { Dialog } from '@/components/Dialog';
import { SshKeyFields } from '@/components/SshKeyFields';
import { DropletProgress, dropletSteps } from '@/components/DropletProgress';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { NextStep } from '@/components/FirstRun';
import { Banner, FormAlert } from '@/components/FormAlert';
import { StepChecklist, type ChecklistItem } from '@/components/Steps';
import { ChevronRight, Plus } from '@/components/icons';
import { ProviderChip, providerChoices, ProviderMark, providerName, RuntimeChip } from '@/components/icons/Chips';
import { copyText, Ident, sshCommand } from '@/components/Ident';
import { Kpi, type KpiTone } from '@/components/Kpi';
import { Menu, type MenuItem } from '@/components/Menu';
import { meterTone } from '@/components/Meters';
import { CommandBox } from '@/components/CommandBox';
import { PageHeader } from '@/components/PageHeader';
import { RoleChip, RoleChoices } from '@/components/ServerRole';
import { ShortList } from '@/components/ShortList';
import { RackUnit, SetupBar, siteCell, siteCellState, siteRank } from '@/components/ServerRack';
import { OldFilesSummary, RestartOldFiles, UpdatesSummary } from '@/components/ServerUpdates';
import { StatusMark } from '@/components/StatusLed';
import { Topology } from '@/components/Topology';
import { visitToast } from '@/components/Toast';
import { Time } from '@/components/Time';
import { Unknown } from '@/components/Unknown';
import { useNow } from '@/hooks/useNow';
import { Reaction, Who } from '@/components/notifications/Outages';
import { usePermissions } from '@/hooks/usePermissions';
import { MoveToProject } from '@/components/MoveToProject';
import { useLivePoll } from '@/hooks/useLivePoll';
import { useServerSwitcher } from '@/hooks/useServerSwitcher';
import { useOnDemand } from '@/hooks/useOnDemand';
import { usePersistentChoice } from '@/hooks/usePersistentChoice';
import { announce } from '@/lib/announce';
import { cn } from '@/lib/cn';
import {
    formatNumber,
    bytesColumn,
    exactBytes,
    formatBytes,
    formatDateTime,
    formatDuration,
    formatList,
    formatLoad,
    formatMemory,
    formatPercent,
    formatServerSize,
    formatTime,
    percentDigits,
    plural,
} from '@/lib/format';
import { FINGERPRINT_COMMAND, isHostKeyMismatch } from '@/lib/hostKey';
import { lookFor, provisionLabels, serverStatus, type IconName, type Tone } from '@/lib/status';
import type {
    FoundRootKey,
    MetricsWeek,
    ProvisionStep,
    ServerDetail,
    ServerMetrics,
    ServerUpdates,
    SiteUnit,
} from '@/types/models';
import type { ServerShowPageProps } from '@/types/pages';

function connectionChecks(server: ServerDetail): ChecklistItem[] {
    return (server.connection?.checks ?? []).map(([label, state]) => ({ key: label, label, state, check: true }));
}

function checklist(steps: ProvisionStep[], waiting: boolean): ChecklistItem[] {
    if (steps.length === 0) {
        return provisionLabels.map((label, index) => ({ key: index, label, state: 'pending' }));
    }
    return [...steps]
        .sort((a, b) => a.position - b.position)
        .map((step) => ({
            key: step.position,
            label: step.label,
            detail: step.status === 'skipped' ? 'Skipped · not needed for this role' : undefined,
            // Before the first run nothing is running yet, whatever the placeholder rows say.
            state: waiting && step.status === 'running' ? 'pending' : step.status,
            duration_ms: step.duration_ms,
            output: step.output,
        }));
}

/** A one-liner to paste in a root shell on the new server. */
function authorizeCommand(key: string): string {
    const quoted = `'${key.trim().replace(/'/g, `'\\''`)}'`;
    return `mkdir -p /root/.ssh && chmod 700 /root/.ssh && touch /root/.ssh/authorized_keys && chmod 600 /root/.ssh/authorized_keys && (grep -Fqx ${quoted} /root/.ssh/authorized_keys || printf '\\n%s\\n' ${quoted} >> /root/.ssh/authorized_keys)`;
}

/*
 * One server (direction E): its state and address in the header; while it
 * is set up, the steps as a timeline; once ready, five KPI tiles, its CPU,
 * memory, disk and load over an hour, a day or 7 days, the system rows with their fixes,
 * its sites as cells and rows, the pinned host key and the danger zone.
 */
export default function ServersShow({
    server,
    steps,
    sites,
    databases = [],
    database_sizes,
    metrics,
    metrics_week,
    updates,
    metric_limits,
    panel_ip_missing,
    can_manage,
    outage,
}: ServerShowPageProps) {
    const pageErrors = usePage().props.errors as Record<string, string | undefined> | undefined;
    const [starting, setStarting] = useState(false);
    const [confirmedAddress, setConfirmedAddress] = useState<string | null>(null);
    const address = `${server.ip_address}:${server.ssh_port}`;
    const consoleAccess = confirmedAddress === address;
    const [startError, setStartError] = useState<string | null>(null);
    /** The server-side fix whose command dialog is open. */
    const [fix, setFix] = useState<FixKind | null>(null);
    const canManage = can_manage === true;
    const project = <ServerProject key={server.id} server={server} manage={canManage} />;
    const { role, deploy: canReact } = usePermissions();
    const owner = role === 'owner';
    const pinned = Boolean(server.host_key_fingerprint);

    const failed = server.status === 'failed';
    const hostKeyMismatch = failed && isHostKeyMismatch(server.provision_error);
    const waiting = server.status === 'waiting';
    const provisioning = server.status === 'provisioning';
    const connection = server.connection;
    const accessBlocked =
        failed && Boolean(server.provision_error?.includes('Setup stopped before changing SSH passwords'));
    // A key of yours already on root is the proof setup needs: say so plainly instead of warning.
    const keyOnRoot = waiting ? server.root_key_choices?.find((key) => key.on_root) : undefined;
    const rootKeys =
        waiting && server.root_key_choices ? (
            <RootKeyAccess
                key={server.id + address}
                server={server}
                keys={server.root_key_choices}
                ready={Boolean(keyOnRoot)}
                onAdded={() => {
                    setConfirmedAddress(null);
                    setStartError(null);
                }}
            />
        ) : null;
    const accessCheck =
        server.provision_step < 4 &&
        !server.console_access &&
        (keyOnRoot ? (
            <Banner tone="success" title="You can still log in after setup">
                {rootKeys}
            </Banner>
        ) : (
            <Banner tone="warning" title="Before Sokmo turns off SSH passwords">
                {rootKeys ?? (
                    <p className="mb-2">
                        <Link className="underline" href="/settings/ssh-keys">
                            Add my SSH key
                        </Link>{' '}
                        to Settings and root’s authorized_keys. Test it in a new terminal, or confirm console access.
                    </p>
                )}
                <label className="flex cursor-pointer items-start gap-2.5">
                    <Checkbox
                        className="mt-0.5"
                        checked={consoleAccess}
                        onCheckedChange={(checked) => setConfirmedAddress(checked ? address : null)}
                    />
                    I have console access to this server from my provider
                </label>
            </Banner>
        ));
    const items = checklist(steps, waiting);
    const droplet = server.droplet;
    // The install command by hand, for a droplet that did not connect on its own.
    const [byHand, setByHand] = useState(() => Boolean(commandFor(server.id)));
    const creating = waiting && !connection?.reported && !byHand ? droplet : undefined;
    const checks = connectionChecks(server);
    const [awaitingReport, setAwaitingReport] = useState(() => waiting && !connection?.reported);
    useEffect(() => {
        if (!connection?.reported) {
            setAwaitingReport(waiting);
            return;
        }
        if (!awaitingReport) return;
        const timer = window.setTimeout(() => setAwaitingReport(false), 600);
        return () => window.clearTimeout(timer);
    }, [connection?.reported, waiting, awaitingReport]);
    const unfinished = items.findIndex((item) => item.state !== 'ok' && item.state !== 'skipped');
    const done = unfinished === -1 ? items.length : unfinished;

    useLivePoll(
        Boolean(waiting && connection?.active) ||
            Boolean(creating && creating.state !== 'failed') ||
            provisioning ||
            server.switching_agent,
        3000,
        ['server', 'steps', 'sites', 'databases', 'fleet'],
    );
    // A server is measured every 5 minutes; a page that stays open shows each measurement within one.
    const [metricsRange, setMetricsRange] = usePersistentChoice('sokmo:server-range', serverRanges, '24h');
    useLivePoll(
        server.status === 'ready' && !server.switching_agent,
        60_000,
        metricsRange === '7d' ? ['metrics', 'metrics_week', 'updates'] : ['metrics', 'updates'],
        'pause',
    );

    function provision() {
        router.post(
            `/servers/${server.id}/provision`,
            { console_access: consoleAccess, address },
            {
                preserveScroll: true,
                onStart: () => {
                    setStarting(true);
                    setStartError(null);
                },
                onError: (errors) =>
                    setStartError(Object.values(errors)[0] ?? 'Couldn’t start provisioning. Try again.'),
                onFinish: () => setStarting(false),
            },
        );
    }

    const startMessages = [startError, pageErrors?.server];
    const ssh = sshCommand(server.ip_address, server.ssh_port);
    const ready = server.status === 'ready';
    const available = ready && !server.unreachable_since;
    const needsSizes = available && server.role === 'database' && databases.length > 0 && database_sizes === undefined;
    useEffect(() => {
        if (needsSizes) {
            router.reload({ only: ['database_sizes'] });
        }
    }, [server.id, needsSizes]);

    const canRetrust = owner && pinned;
    const switcher = useServerSwitcher(server);
    const downSites = sites.filter((site) => site.status === 'down').length;
    const orderedSites = [...sites].sort(
        (a, b) =>
            siteRank(a) - siteRank(b) ||
            Number(siteCellState(b) === 'warn') - Number(siteCellState(a) === 'warn') ||
            a.name.localeCompare(b.name) ||
            a.domain.localeCompare(b.domain),
    );

    if (creating) {
        return (
            <>
                <PageHeader
                    icon="server"
                    crumbs={[
                        { label: 'Servers', href: '/servers' },
                        { label: server.name, switcher },
                    ]}
                    title={<span className="font-mono tracking-[-0.02em]">{server.name}</span>}
                    actions={project}
                    badge={<RoleChip role={server.role} />}
                />
                <DropletProgress
                    server={server}
                    droplet={creating}
                    setup={items}
                    canManage={canManage}
                    onCommand={() => setByHand(true)}
                    remove={<RemoveServerButton server={server} disabled={false} />}
                />
            </>
        );
    }
    if (waiting && connection && (!connection.reported || connection.failures.length > 0)) {
        return (
            <>
                <PageHeader
                    icon="server"
                    crumbs={[
                        { label: 'Servers', href: '/servers' },
                        { label: server.name, switcher },
                    ]}
                    title="Connect your server"
                    actions={project}
                    badge={<RoleChip role={server.role} />}
                />
                {canManage ? (
                    <Waiting key={server.id} server={server} reveal={awaitingReport} />
                ) : (
                    <ReadOnlyNote>Waiting for an owner or admin to connect this server.</ReadOnlyNote>
                )}
            </>
        );
    }
    if (waiting && connection?.confirmation) {
        const { source, address: reported, nonce } = connection.confirmation;
        return (
            <>
                <PageHeader
                    icon="server"
                    crumbs={[
                        { label: 'Servers', href: '/servers' },
                        { label: server.name, switcher },
                    ]}
                    title="Confirm server address"
                    actions={project}
                />
                {nonce ? (
                    <Banner tone="warning" title="The addresses don’t match">
                        <p className="mb-3 break-words">
                            The report came from {source} but the server says it is {reported}. Continue?
                        </p>
                        {startMessages.map(
                            (message) =>
                                message && (
                                    <p role="alert" key={message}>
                                        {message}
                                    </p>
                                ),
                        )}
                        <ActionBar cancel="/servers" busy={starting}>
                            <Button
                                variant="primary"
                                loading={starting}
                                onClick={() =>
                                    router.post(
                                        `/servers/${server.id}/connect/confirm`,
                                        { nonce },
                                        {
                                            onStart: () => setStarting(true),
                                            onFinish: () => setStarting(false),
                                            onError: (errors) =>
                                                setStartError(Object.values(errors)[0] ?? 'Reload and try again.'),
                                        },
                                    )
                                }
                            >
                                Continue
                            </Button>
                        </ActionBar>
                    </Banner>
                ) : (
                    <ReadOnlyNote>An owner needs to confirm the server address.</ReadOnlyNote>
                )}
                {canManage && <RemoveServerButton server={server} disabled={starting} />}
            </>
        );
    }
    if ((waiting && connection) || accessBlocked) {
        return (
            <>
                <PageHeader
                    icon="server"
                    crumbs={[
                        { label: 'Servers', href: '/servers' },
                        { label: server.name, switcher },
                    ]}
                    title={server.name}
                    description={address}
                    badge={<RoleChip role={server.role} />}
                    actions={
                        <>
                            {project}
                            {waiting && canManage && <EditServer server={server} />}
                        </>
                    }
                />
                {canManage ? (
                    <FormLayout aside={<ConnectionStatus server={server} reveal={awaitingReport} />}>
                        <Card>
                            <CardHeader
                                title="Confirm access"
                                icon="ssh-key"
                                description="Check your recovery options before setup"
                            />
                            <div className="grid gap-3 p-4">
                                {pinned ? accessCheck : <HostKeyCard server={server} mismatch={false} />}
                                {accessBlocked && (
                                    <p className="text-ui text-attention-fg">
                                        No matching owner key found. Check both copies of your key.
                                    </p>
                                )}
                                {[...new Set(startMessages.filter(Boolean))].map((message) => (
                                    <p role="alert" key={message} className="text-ui text-attention-fg">
                                        {message}
                                    </p>
                                ))}
                                <ActionBar cancel="/servers" busy={starting}>
                                    <Button variant="primary" disabled={!pinned} loading={starting} onClick={provision}>
                                        Continue setup
                                    </Button>
                                </ActionBar>
                                {waiting && (
                                    <details className="group">
                                        <Summary>Server options</Summary>
                                        <RemoveServerButton server={server} disabled={false} />
                                    </details>
                                )}
                            </div>
                        </Card>
                    </FormLayout>
                ) : (
                    <ReadOnlyNote>An owner or admin needs to confirm access.</ReadOnlyNote>
                )}
            </>
        );
    }
    const unreachable =
        failed &&
        server.provision_step === 0 &&
        !hostKeyMismatch &&
        /timed out|connection refused|no route to host|network is unreachable|connect to host|connection reset/i.test(
            server.provision_error ?? '',
        );
    const menu: MenuItem[] = [
        {
            label: 'Copy SSH command',
            detail: ssh,
            onSelect: () => copyText(ssh, 'the SSH command'),
        },
        ...(ready && canManage
            ? [
                  {
                      label: 'Reboot…',
                      detail: sites.length > 0 ? `${plural(sites.length, 'site')} down for about 40\u00a0s` : undefined,
                      onSelect: () => setFix('reboot'),
                  },
              ]
            : []),
        ...(canRetrust
            ? [
                  {
                      label: 'Re-trust host key…',
                      detail: 'Only after a rebuild; goes to the danger zone',
                      danger: true,
                      onSelect: focusRetrust,
                  },
              ]
            : []),
    ];

    const meta = [
        server.ssh_port && server.ssh_port !== 22 ? `port ${server.ssh_port}` : null,
        formatServerSize(server.size_label),
        server.role !== 'app' && server.postgres_version ? `PostgreSQL ${server.postgres_version}` : null,
    ]
        .filter(Boolean)
        .join(' · ');
    const provider = providerName(server.provider);

    return (
        <>
            <PageHeader
                icon="server"
                crumbs={[
                    { label: 'Servers', href: '/servers' },
                    { label: server.name, switcher },
                ]}
                title={<span className="font-mono tracking-[-0.02em]">{server.name}</span>}
                badge={
                    <>
                        <StateLabel
                            size="sm"
                            look={
                                waiting
                                    ? { label: 'Waiting for its key', tone: 'neutral', icon: 'ssh-key' }
                                    : server.unreachable_since
                                      ? { label: 'Unreachable', tone: 'bad', icon: 'badge-failed' }
                                      : lookFor(serverStatus, server.status)
                            }
                        />
                        {downSites > 0 && sites.length > 1 && (
                            <a href="#sites-title" className="tap-compact rounded-full hover:underline">
                                <StatusPill tone="bad">
                                    {formatNumber(downSites)} of {plural(sites.length, 'site')} down
                                </StatusPill>
                            </a>
                        )}
                    </>
                }
                description={
                    <span className="flex flex-wrap items-center gap-x-3 gap-y-1 font-mono text-[12px] text-fg-muted">
                        <Ident
                            kind="ip"
                            value={server.ip_address}
                            ssh
                            sshPort={server.ssh_port}
                            showCopy
                            className="text-[12px] text-fg-2"
                        />
                        {meta && <span className="[overflow-wrap:anywhere]">{meta}</span>}
                        <RoleChip role={server.role} />
                        {provider && (
                            <span className="inline-flex items-center gap-1.5 font-sans">
                                <ProviderChip provider={server.provider} />
                            </span>
                        )}
                        {server.created_at && (
                            <Time at={server.created_at} mode="date" prefix="added " focusable className="font-sans" />
                        )}
                    </span>
                }
                actions={
                    <>
                        {project}
                        {canManage && (waiting || ready) && <EditServer server={server} />}
                        <Menu label={`More actions for ${server.name}`} items={menu} />
                        {available && canManage && sites.length > 0 && (
                            <Button href={`/sites/create?server=${server.id}`} icon="site" variant="primary">
                                Add a site
                            </Button>
                        )}
                    </>
                }
            />

            {Boolean(server.open_alerts?.length) && <OpenAlerts alerts={server.open_alerts!} />}

            {server.unreachable_since && (
                <div className="flex flex-wrap items-center gap-3 rounded-lg border border-danger-line bg-danger-muted px-4 py-3 text-ui text-danger-fg">
                    <div className="min-w-0 flex-1 basis-64">
                        <strong>
                            <Time at={server.unreachable_since} mode="date" prefix="Unreachable since " focusable />
                        </strong>
                        <p className="[overflow-wrap:anywhere]">{server.metrics_error}</p>
                        {outage && (
                            <p>
                                <Who outage={outage} />
                            </p>
                        )}
                    </div>
                    {canManage && (
                        <a className="inline-flex items-center underline" href="#remove-server">
                            Remove server
                        </a>
                    )}
                    {outage && canReact && <Reaction outage={outage} />}
                </div>
            )}

            {pinned && server.status === 'provisioning' && <NextStep after="server" id={server.id} />}

            {!pinned && <HostKeyCard server={server} mismatch={false} />}

            {ready && server.role === 'database' && (
                <Card as="section">
                    <CardHeader title="Databases" icon="database" />
                    {databases.length > 0 && (
                        <div className="border-b border-line px-4 pt-1 pb-4">
                            <Topology
                                database={server}
                                links={databases.map((db) => ({
                                    site: {
                                        id: db.site_id,
                                        name: db.site_name,
                                        status: db.status,
                                        response_ms: db.response_ms,
                                    },
                                    app: { id: db.app_server_id, name: db.app_server },
                                    network: db.network,
                                }))}
                            />
                        </div>
                    )}
                    {databases.length ? (
                        <ShortList
                            rows={databases}
                            noun="database"
                            label={`Databases on ${server.name}`}
                            placeholder="Search by database or site"
                            textOf={(db) => [db.name, db.site_name]}
                            className="mx-4 mb-3 divide-y divide-line text-ui"
                        >
                            {(db) => (
                                <li key={db.site_id} className="flex items-center justify-between gap-4 py-3">
                                    <div className="min-w-0">
                                        <code className="block truncate text-fg">{db.name}</code>
                                        <p className="mt-0.5 truncate text-[12px] text-fg-muted">
                                            Used by{' '}
                                            <Link
                                                className="tap-compact text-fg-2 hover:underline"
                                                href={'/sites/' + db.site_id + '?tab=database'}
                                            >
                                                {db.site_name}
                                            </Link>
                                        </p>
                                    </div>
                                    {server.unreachable_since || (database_sizes && !(db.name in database_sizes)) ? (
                                        <span className="shrink-0 text-fg-muted">Size unavailable</span>
                                    ) : database_sizes ? (
                                        <span
                                            title={exactBytes(database_sizes[db.name])}
                                            className="shrink-0 tabular-nums text-fg-muted"
                                        >
                                            {formatBytes(database_sizes[db.name])}
                                        </span>
                                    ) : (
                                        <span className="shrink-0 text-fg-muted">Loading size…</span>
                                    )}
                                </li>
                            )}
                        </ShortList>
                    ) : (
                        <p className="px-4 pb-4 text-ui text-fg-muted">
                            {available
                                ? 'No databases yet. Choose this server when creating a site.'
                                : 'No databases yet.'}
                        </p>
                    )}
                </Card>
            )}
            {available && server.role !== 'database' && sites.length === 0 && (
                <EmptyState
                    art="sites"
                    title="Ready for your first site"
                    action={
                        canManage && (
                            <EmptyStateAction href={`/sites/create?server=${server.id}`}>
                                Add a site on {server.name}
                            </EmptyStateAction>
                        )
                    }
                >
                    {canManage
                        ? 'Choose a repository and a domain to deploy on this server.'
                        : 'Ask an owner or admin to add a site to this server.'}
                </EmptyState>
            )}

            {waiting && (
                <FormLayout
                    aside={
                        <Card>
                            <CardHeader title="What happens next" icon="system" description="Provisioning steps" />
                            <StepChecklist items={items} waterfall />
                        </Card>
                    }
                >
                    <Card as="section" aria-labelledby="access-title">
                        <CardHeader
                            id="access-title"
                            icon="ssh-key"
                            title="Authorize Sokmo, then press Start"
                            description="two steps, then the server sets itself up"
                        />
                        <ol className="flex list-none flex-col divide-y divide-line-muted border-t border-line">
                            <li className="flex gap-3 px-4 py-4">
                                <StepNumber n={1} />
                                <div className="flex min-w-0 flex-auto flex-col gap-2.5">
                                    <p className="text-[13px] leading-relaxed">
                                        Add Sokmo&apos;s key to <strong className="font-semibold">root</strong>&apos;s{' '}
                                        <InlineCode>~/.ssh/authorized_keys</InlineCode> on{' '}
                                        <InlineCode>{server.ip_address}</InlineCode>. On DigitalOcean you can also paste
                                        it as an SSH key when you create the droplet.
                                    </p>
                                    {server.public_key ? (
                                        <>
                                            <PublicKey value={server.public_key} />
                                            <p className="text-[12.5px] text-fg-muted">
                                                Already on the server as root? This adds the key and nothing else:
                                            </p>
                                            <CommandBox
                                                value={authorizeCommand(server.public_key)}
                                                label="Copy command"
                                            />
                                        </>
                                    ) : (
                                        <Banner tone="danger">
                                            This server has no key yet. Reload the page; if it stays empty, add the
                                            server again.
                                        </Banner>
                                    )}
                                </div>
                            </li>
                            <li className="flex gap-3 px-4 py-4">
                                <StepNumber n={2} />
                                <div className="flex min-w-0 flex-auto flex-col items-start gap-3">
                                    <p className="text-[13px] leading-relaxed">
                                        Press Start. Sokmo connects over SSH
                                        {server.ssh_port && server.ssh_port !== 22
                                            ? ` on port ${server.ssh_port}`
                                            : ''}{' '}
                                        and works through the eight steps below.
                                    </p>
                                    {canManage ? (
                                        <>
                                            {pinned && accessCheck}
                                            <FormAlert title="Couldn’t start" messages={startMessages} />
                                            <ActionBar cancel="/servers" busy={starting}>
                                                <Button
                                                    icon="deploy"
                                                    variant="primary"
                                                    onClick={provision}
                                                    disabled={!pinned}
                                                    loading={starting}
                                                    loadingText="Starting…"
                                                >
                                                    Start provisioning
                                                </Button>
                                            </ActionBar>
                                        </>
                                    ) : (
                                        <ReadOnlyNote>Only owners and admins can start provisioning.</ReadOnlyNote>
                                    )}
                                </div>
                            </li>
                        </ol>
                    </Card>
                </FormLayout>
            )}

            {(provisioning || failed) && (
                <Card as="section" aria-labelledby="setup-title" className={cn(failed && 'border-danger-line')}>
                    <CardHeader
                        icon="server"
                        id="setup-title"
                        title={
                            hostKeyMismatch
                                ? 'Stopped: this server’s identity changed'
                                : failed
                                  ? unreachable
                                      ? 'Couldn’t reach your server over SSH'
                                      : 'Setup stopped'
                                  : 'Setting up the server'
                        }
                        actions={
                            <span className="num text-[11.5px] text-fg-muted">
                                {done}/{items.length} steps
                            </span>
                        }
                    />
                    <div className="flex flex-col gap-3 px-4 pb-3">
                        <p className="prose-width text-[12.5px] leading-relaxed text-fg-muted">
                            {hostKeyMismatch
                                ? 'The server answered with a different SSH host key than the one Sokmo trusted, so nothing was sent to it. Read “SSH host key” below before you retry.'
                                : failed
                                  ? unreachable
                                      ? `Allow SSH from the panel through your provider’s firewall on port ${server.ssh_port ?? 22}. Check that SSH is running, then retry.`
                                      : 'One step failed, so setup stopped there. Fix what it needs on the server, then retry: setup resumes at the step that failed.'
                                  : 'This takes a few minutes. You can leave this page; setup keeps going and every step is logged.'}
                        </p>
                        <SetupBar total={items.length} done={done} failed={failed} />
                        {failed && server.provision_error && (
                            <pre className="rounded-md border border-danger-line bg-danger-muted px-3 py-2.5 font-mono text-[11.5px] leading-relaxed whitespace-pre-wrap text-danger-fg [overflow-wrap:anywhere]">
                                {server.provision_error}
                            </pre>
                        )}
                    </div>
                    <div aria-live="polite" className="border-t border-line">
                        <StepChecklist
                            items={[...(droplet ? dropletSteps(droplet, true) : []), ...checks, ...items]}
                            reveal={awaitingReport ? checks.length : 0}
                            waterfall
                        />
                    </div>
                    {failed && !hostKeyMismatch && server.public_key && (
                        <details className="group border-t border-line">
                            <Summary>Couldn’t connect? Check Sokmo’s key is on the server</Summary>
                            <div className="flex flex-col gap-2 px-4 pb-4">
                                <PublicKey value={server.public_key} />
                                <CommandBox value={authorizeCommand(server.public_key)} label="Copy command" />
                            </div>
                        </details>
                    )}
                    {failed && (
                        <div className="flex flex-col items-start gap-3 border-t border-line px-4 py-3.5">
                            {canManage ? (
                                <>
                                    <FormAlert title="Couldn’t retry" messages={startMessages} />
                                    <ActionBar>
                                        <Button
                                            icon="rollback"
                                            variant={hostKeyMismatch ? 'default' : 'primary'}
                                            onClick={provision}
                                            disabled={!pinned}
                                            loading={starting}
                                            loadingText="Retrying…"
                                        >
                                            Retry
                                        </Button>
                                        {hostKeyMismatch && (
                                            <Button href="#host-key" icon="firewall">
                                                Check the host key
                                            </Button>
                                        )}
                                    </ActionBar>
                                </>
                            ) : (
                                <ReadOnlyNote>Only owners and admins can retry provisioning.</ReadOnlyNote>
                            )}
                        </div>
                    )}
                </Card>
            )}

            {ready && (
                <Card>
                    <CardHeader icon="ssh-key" title="Panel SSH access" />
                    <div
                        className="flex flex-col items-start gap-3 px-4 pb-4 text-[13px] text-fg-muted"
                        aria-live="polite"
                    >
                        {server.ssh_user === 'sokmo' && !server.public_key ? (
                            <>
                                <p>
                                    Sokmo connects as <InlineCode>sokmo</InlineCode>. SSH uses keys only. Your server
                                    controls root access.
                                </p>
                                <p>
                                    Sokmo agent <InlineCode>{server.agent_version ?? 'not checked yet'}</InlineCode>
                                    {server.agent_version && !server.agent_update_error ? (
                                        ', kept current from apt.sokmo.io.'
                                    ) : (
                                        <>
                                            . Sokmo checks it every five minutes and updates it to at least{' '}
                                            <InlineCode>{server.agent_required}</InlineCode>.
                                        </>
                                    )}
                                </p>
                                <FormAlert title="Couldn’t update the agent" messages={[server.agent_update_error]} />
                            </>
                        ) : (
                            <>
                                {server.ssh_user === 'sokmo' ? (
                                    <p>Sokmo verified the agent. Finish switching to retire the panel’s root key.</p>
                                ) : (
                                    <p className="prose-width">
                                        Sokmo connects as root. Switching replaces the panel’s root key with a
                                        restricted agent key and reapplies each site’s services. SSH will accept keys
                                        only. Your own SSH keys stay in place.
                                    </p>
                                )}
                                <FormAlert
                                    title="Couldn’t switch to the agent"
                                    messages={[server.agent_error, pageErrors?.server]}
                                />
                                {canManage && server.agent_error && server.public_key && (
                                    <details>
                                        <Summary>Check the panel’s bootstrap key</Summary>
                                        <PublicKey value={server.public_key} />
                                    </details>
                                )}
                                {canManage && (
                                    <ActionBar>
                                        <Button
                                            loading={server.switching_agent || starting}
                                            loadingText="Switching…"
                                            onClick={() =>
                                                router.post(
                                                    `/servers/${server.id}/agent`,
                                                    {},
                                                    {
                                                        preserveScroll: true,
                                                        onStart: () => setStarting(true),
                                                        onFinish: () => setStarting(false),
                                                    },
                                                )
                                            }
                                        >
                                            Switch to the Sokmo agent
                                        </Button>
                                    </ActionBar>
                                )}
                            </>
                        )}
                    </div>
                </Card>
            )}

            {panel_ip_missing && ready && (
                <section aria-labelledby="panel-ip-title">
                    <Banner tone="warning" title={<span id="panel-ip-title">fail2ban may lock the panel out</span>}>
                        <p>Sokmo doesn’t know its own public IP, so a few failed SSH logins could get it banned.</p>
                        <details className="group mt-1.5">
                            <summary className="inline-flex min-h-7 cursor-pointer list-none items-center gap-1 rounded-sm font-medium text-fg hover:underline hover:underline-offset-4 [&::-webkit-details-marker]:hidden">
                                <ChevronRight
                                    size={14}
                                    aria-hidden="true"
                                    className="ui-chevron shrink-0 text-fg-2 group-open:rotate-90"
                                />
                                How to fix
                            </summary>
                            <p className="mt-1 max-w-[68ch] pl-[18px] leading-relaxed text-fg-muted">
                                Set <InlineCode>SOKMO_PANEL_IP</InlineCode> in the panel’s <InlineCode>.env</InlineCode>{' '}
                                to its public address (several are fine, comma-separated), then restart the panel. The
                                server’s fail2ban then allow-lists it, and deploys keep working after a few failed
                                logins.
                            </p>
                        </details>
                    </Banner>
                </section>
            )}

            {(available || (ready && metrics)) && (
                <Health
                    metrics={metrics}
                    week={metrics_week}
                    range={metricsRange}
                    setRange={setMetricsRange}
                    server={server}
                    waiting={updates}
                    limits={metric_limits}
                    onFix={canManage ? setFix : undefined}
                    siteCount={sites.length}
                />
            )}
            {ready && canManage && metric_limits && (
                <AlertLimits key={server.id} id={server.id} limits={metric_limits} />
            )}
            {ready && (
                <Maintenance
                    server={server}
                    canManage={canManage}
                    sites={sites}
                    postgresOld={updates?.old_files.some((row) => row.kind === 'postgresql')}
                />
            )}

            {sites.length > 0 && (
                <Card as="section" aria-labelledby="sites-title">
                    <CardHeader
                        id="sites-title"
                        title="Sites on this server"
                        icon="site"
                        description={sites.length > 0 ? `${plural(sites.length, 'site')} · problems first` : undefined}
                        actions={
                            available &&
                            canManage &&
                            sites.length > 0 && (
                                <span className="flex flex-wrap items-center gap-1">
                                    <Button
                                        href={`/status-pages/create?server=${server.id}`}
                                        size="sm"
                                        variant="invisible"
                                    >
                                        Create a status page
                                    </Button>
                                    <Button
                                        href={`/sites/create?server=${server.id}`}
                                        size="sm"
                                        variant="invisible"
                                        icon={Plus}
                                    >
                                        Add a site
                                    </Button>
                                </span>
                            )
                        }
                    />

                    <ShortList
                        rows={orderedSites}
                        noun="site"
                        label={`Sites on ${server.name}`}
                        placeholder="Search by name or domain"
                        textOf={(site) => [site.name, site.domain]}
                        above={
                            orderedSites.length > 5 && (
                                <div className="px-4 pb-3">
                                    <CellGrid cells={orderedSites.map(siteCell)} label={`Sites on ${server.name}`} />
                                </div>
                            )
                        }
                        className="flex flex-col divide-y border-t border-line"
                    >
                        {(site) => <RackUnit key={site.id} site={site} />}
                    </ShortList>
                </Card>
            )}

            {pinned && <HostKeyCard server={server} mismatch={hostKeyMismatch} />}

            {ready && steps.length > 0 && (
                <Card as="section" aria-label="Setup steps">
                    <details className="group">
                        <Summary>
                            Setup steps
                            <span className="num ml-auto text-[11.5px] font-normal text-fg-muted">
                                {done}/{items.length} done
                            </span>
                        </Summary>
                        <div className="border-t border-line">
                            <StepChecklist items={items} waterfall />
                        </div>
                    </details>
                </Card>
            )}

            {(canManage || (server.host_key_fingerprint && !hostKeyMismatch)) && (
                <Card as="section" aria-labelledby="danger-title" className="border-danger-line/60">
                    <CardHeader id="danger-title" title="Danger zone" icon="alert" />
                    {server.host_key_fingerprint && !hostKeyMismatch && (
                        <div className="flex flex-wrap items-center gap-x-6 gap-y-3 border-t border-line px-4 py-3.5">
                            <div className="flex min-w-0 flex-[1_1_320px] flex-col gap-0.5">
                                <h3 className="text-[13px] font-medium text-fg">Re-trust the SSH host key</h3>
                                <p className="text-[12.5px] text-fg-muted">
                                    After a rebuild or key change, forget the old key and verify the new fingerprint
                                    before connecting.
                                </p>
                            </div>
                            {owner ? (
                                <RetrustButton server={server} mismatch={false} />
                            ) : (
                                <span className="text-[12.5px] text-fg-muted">
                                    Only owners can re-trust a host key.
                                </span>
                            )}
                        </div>
                    )}
                    {canManage && (
                        <div className="flex flex-wrap items-center gap-x-6 gap-y-3 border-t border-line px-4 py-3.5">
                            <div className="flex min-w-0 flex-[1_1_320px] flex-col gap-0.5">
                                <h3 id="remove-server" className="scroll-mt-24 text-[13px] font-medium text-fg">
                                    Remove from Sokmo
                                </h3>
                                <p className="prose-width text-[12.5px] text-fg-muted">
                                    {databases.length > 0
                                        ? server.unreachable_since
                                            ? 'Remove the sites that keep their database here first.'
                                            : 'Move or remove the hosted databases first.'
                                        : server.unreachable_since
                                          ? 'This server does not answer. You can take it off the panel, with any sites on it.'
                                          : sites.length > 0
                                            ? `Move or remove its ${sites.length === 1 ? 'site' : plural(sites.length, 'site')} first.`
                                            : 'Sokmo forgets the server, its setup record and metrics. The server itself keeps running until you delete it at its provider.'}
                                </p>
                            </div>
                            {server.unreachable_since ? (
                                <ForgetServer server={server} sites={sites} disabled={databases.length > 0} />
                            ) : (
                                <RemoveServerButton
                                    server={server}
                                    disabled={sites.length > 0 || databases.length > 0}
                                />
                            )}
                        </div>
                    )}
                </Card>
            )}

            {ready && <FixDialog kind={fix} onClose={() => setFix(null)} ssh={ssh} sites={sites} />}
        </>
    );
}

type RootKeyChoices = NonNullable<ServerDetail['root_key_choices']>;

function RootKeyAccess({
    server,
    keys,
    ready,
    onAdded,
}: {
    server: ServerDetail;
    keys: RootKeyChoices;
    ready: boolean;
    onAdded: () => void;
}) {
    const [open, setOpen] = useState(false);
    const [added, setAdded] = useState('');
    const [selected, setSelected] = useState<string | null>(null);
    const [error, setError] = useState('');
    const form = useForm({ name: '', public_key: '' });
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const command = sshCommand(server.ip_address, server.ssh_port);
    const found = !ready ? server.connection?.found_keys : undefined;

    function close() {
        setOpen(false);
        setError('');
        form.resetAndClearErrors();
    }

    function add(key?: RootKeyChoices[number] | FoundRootKey) {
        if (form.processing) return;
        const claim = key && 'kind' in key;
        setSelected(key?.fingerprint ?? null);
        setError('');
        form.transform((data) => {
            if (!key) return data;
            return claim ? { fingerprint: key.fingerprint } : { ssh_key_id: key.id };
        });
        form.post(`/servers/${server.id}/root-keys${claim ? '/claim' : ''}`, {
            preserveScroll: true,
            onSuccess: () => {
                if (!claim) setAdded(key?.name ?? form.data.name.trim());
                onAdded();
                close();
            },
            onError: (errors) => {
                if (claim) {
                    setError(Object.values(errors)[0] ?? 'Couldn’t save this key.');
                    return;
                }
                setError(errors.ssh_key_id ?? '');
                focusError();
            },
            onHttpException: (response) => {
                setError(
                    response.status === 429
                        ? 'Too many attempts. Try again in a minute.'
                        : 'Couldn’t add the key. Reload and try again.',
                );
                return false;
            },
            onNetworkError: () => {
                setError('Check your connection and try again.');
                return false;
            },
        });
    }

    return (
        <>
            {found && found.length > 0 && (
                <div className="mb-2">
                    <p className="mb-1">Keys already on root. Pick yours so setup knows you can log in:</p>
                    <ul className="flex flex-col gap-1.5">
                        {found.map((key) => (
                            <li
                                key={key.fingerprint}
                                className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1"
                            >
                                <span className="min-w-0 [overflow-wrap:anywhere]">
                                    <bdi className="font-medium">{key.comment || key.kind}</bdi>{' '}
                                    <code className="font-mono text-[11px] opacity-75" title={key.fingerprint}>
                                        {key.fingerprint.slice(7, 19)}…
                                    </code>
                                </span>
                                <Button
                                    size="sm"
                                    disabled={form.processing && selected !== key.fingerprint}
                                    loading={form.processing && selected === key.fingerprint}
                                    onClick={() => add(key)}
                                >
                                    This is my key
                                </Button>
                            </li>
                        ))}
                    </ul>
                    {!open && <FormAlert messages={[error]} />}
                </div>
            )}
            {ready || added ? (
                <p role="status" className="mb-1 flex flex-wrap items-center gap-x-1.5 gap-y-1">
                    <span>
                        <strong className="font-medium">{added || keys.find((key) => key.on_root)?.name}</strong> is on
                        root. Test it:
                    </span>
                    <Ident kind="text" value={command} label="SSH command" showCopy />
                </p>
            ) : (
                !found?.length && <p className="mb-1">Add your SSH key so you can still log in as root after setup.</p>
            )}
            <button
                type="button"
                aria-haspopup="dialog"
                disabled={form.processing}
                onClick={() => {
                    setError('');
                    setOpen(true);
                }}
                className="tap-compact mb-2 text-[12.5px] font-medium underline underline-offset-4 hover:opacity-80 disabled:opacity-50"
            >
                {ready || added ? 'Add another key' : found?.length ? 'Use a different key' : 'Add my SSH key'}
            </button>
            <Dialog
                open={open}
                title="Add my SSH key"
                description="This grants root access. Removing a saved key from Settings leaves it on root until you remove it on the server."
                onClose={close}
                locked={form.processing}
            >
                <form
                    ref={formRef}
                    noValidate
                    className="grid gap-3"
                    onSubmit={(event) => {
                        event.preventDefault();
                        add();
                    }}
                >
                    <FormAlert messages={[error]} />
                    {keys.length > 0 && (
                        <ul className="divide-y divide-line-muted border-y border-line">
                            {keys.map((key) => (
                                <li key={key.id} className="flex items-center justify-between gap-3 py-2.5">
                                    <div className="min-w-0 [overflow-wrap:anywhere]">
                                        <div className="text-[13px]">{key.name}</div>
                                        <code className="font-mono text-[11px] text-fg-muted" title={key.fingerprint}>
                                            {key.fingerprint.slice(0, 19)}…
                                        </code>
                                    </div>
                                    {key.on_root ? (
                                        <span className="shrink-0 text-[12px] text-success-fg">On root</span>
                                    ) : (
                                        <Button
                                            type="button"
                                            size="sm"
                                            variant="default"
                                            disabled={form.processing && selected !== key.fingerprint}
                                            loading={form.processing && selected === key.fingerprint}
                                            onClick={() => add(key)}
                                        >
                                            Add to root
                                        </Button>
                                    )}
                                </li>
                            ))}
                        </ul>
                    )}
                    <h3 className="text-[13px] font-semibold">Paste a new key</h3>
                    <SshKeyFields form={form} />
                    <ActionBar cancel={close} busy={form.processing}>
                        <Button
                            type="submit"
                            variant="primary"
                            disabled={form.processing && selected !== null}
                            loading={form.processing && !selected}
                        >
                            Save and add to root
                        </Button>
                    </ActionBar>
                </form>
            </Dialog>
        </>
    );
}

/** Moves to the re-trust button wherever it sits (danger zone, or the host-key card on a mismatch). */
function focusRetrust() {
    const button = document.querySelector<HTMLButtonElement>('[data-retrust] button');
    if (!button) {
        return;
    }
    const reduce = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    button.scrollIntoView({ block: 'center', behavior: reduce ? 'auto' : 'smooth' });
    button.focus({ preventScroll: true });
}

type FixKind = 'reboot' | 'updates' | 'services';

/**
 * What a fix does to the sites, and the command that does it. Sokmo has no
 * route for these yet, so the dialog hands over the command instead of
 * pretending to run it.
 */
function FixDialog({
    kind,
    onClose,
    ssh,
    sites,
}: {
    kind: FixKind | null;
    onClose: () => void;
    ssh: string;
    sites: SiteUnit[];
}) {
    const remote =
        kind === 'reboot'
            ? 'sudo reboot'
            : kind === 'updates'
              ? 'sudo apt-get update && sudo apt-get upgrade -y'
              : 'sudo needrestart -r a';
    const command = `${ssh} '${remote}'`;
    const title =
        kind === 'reboot'
            ? 'Reboot this server?'
            : kind === 'updates'
              ? 'Install updates now?'
              : 'Restart services on old files?';
    const consequence =
        kind === 'reboot'
            ? sites.length === 0
                ? 'Nothing is hosted here yet, so nothing goes down.'
                : sites.length === 1
                  ? 'The site on it stops answering for about 40 seconds while the server restarts.'
                  : `All ${plural(sites.length, 'site')} on it stop answering for about 40 seconds while the server restarts.`
            : kind === 'updates'
              ? 'Installs every waiting package, also those the server leaves to you. Services that use an updated library may restart for a second, and a new kernel needs a reboot after.'
              : 'Restarts services that still run old copies of updated libraries. Requests they are handling can fail for a moment. Sites and PostgreSQL stay as they are: deploy a site to renew it.';

    return (
        <Dialog open={kind !== null} onClose={onClose} title={title} description={consequence}>
            {kind === 'reboot' && sites.length > 0 && (
                <ul aria-label="Sites that go down" className="flex flex-col gap-1 border-y border-line-muted py-2">
                    {sites.map((site) => (
                        <li key={site.id} className="min-w-0 text-ui text-fg">
                            <span className="block truncate" title={site.name}>
                                {site.name}
                            </span>
                            <span className="block truncate text-xs text-fg-muted" title={site.domain}>
                                {site.domain}
                            </span>
                        </li>
                    ))}
                </ul>
            )}
            <div className="flex flex-col gap-1.5">
                <p className="text-ui text-fg-muted">
                    Sokmo can’t run this from the panel yet. Run it from a terminal that has your SSH key:
                </p>
                <code className="rounded-md bg-code px-3 py-2 font-mono text-mono-sm break-all text-code-fg">
                    {command}
                </code>
            </div>
            <ActionBar cancel={onClose} focusCancel>
                <Button
                    variant="primary"
                    onClick={() => {
                        copyText(command, 'the command');
                        onClose();
                    }}
                >
                    Copy the command
                </Button>
            </ActionBar>
        </Dialog>
    );
}

/** Readings older than this are called stale. */
const STALE_MS = 20 * 60 * 1000;
/** "50.7 of 85.9 GB free": one unit, so it fits a tile on a phone. */
function freeOf(free: number | null | undefined, total: number | null | undefined): string {
    if (typeof free !== 'number' || typeof total !== 'number') {
        return 'not measured';
    }
    const size = bytesColumn([total]);
    return `${size.format(free)} of ${size.format(total)}\u00a0${size.unit} free`;
}

const serverRanges = ['1h', '24h', '7d'] as const;
const rangeWords = { '1h': 'Last hour', '24h': 'Last 24 hours', '7d': 'Last 7 days' };

const kpiTone: Record<Tone, KpiTone> = {
    ok: 'ok',
    warn: 'warn',
    bad: 'bad',
    info: 'info',
    done: 'neutral',
    neutral: 'neutral',
};

const lineTone: Record<Tone, LineTone> = {
    ok: 'neutral',
    warn: 'warn',
    bad: 'bad',
    info: 'info',
    done: 'neutral',
    neutral: 'neutral',
};

const measures = [
    ['cpu', 'CPU load'],
    ['memory', 'Memory'],
    ['disk', 'Disk'],
] as const;

function OpenAlerts({ alerts }: { alerts: string[] }) {
    const names = alerts.map((name, i) => (i ? name.replace(/^(Memory|Disk)/, (word) => word.toLowerCase()) : name));
    const several = names.length > 1;
    return (
        <Banner tone="warning" title={`${formatList(names)} ${several ? 'need' : 'needs'} a look`}>
            {several ? 'They went past the limits' : 'It went past the limit'} set for this server. Health below shows
            the latest readings.
        </Banner>
    );
}

function AlertLimits({ id, limits }: { id: string; limits: NonNullable<ServerShowPageProps['metric_limits']> }) {
    const form = useForm({
        cpu: String(limits.cpu),
        memory: String(limits.memory),
        disk: String(limits.disk),
    });
    return (
        <Card>
            <details>
                <summary className="min-h-11 cursor-pointer px-4 py-3 text-ui font-medium">
                    Alert limits
                    <span className="ml-2 inline-flex flex-wrap gap-x-3 text-xs font-normal text-fg-muted">
                        {measures.map(([key, label]) => (
                            <span key={key}>
                                {label} {limits[key] ? `${limits[key]}%` : 'off'}
                            </span>
                        ))}
                    </span>
                </summary>
                <form
                    className="grid gap-3 border-t border-line p-4 text-ui"
                    onSubmit={(event) => {
                        event.preventDefault();
                        form.put(`/servers/${id}/metric-limits`, { preserveScroll: true });
                    }}
                >
                    <p>
                        Use 10 to 100, or 0 to turn an alert off. Changing a limit closes its alert without sending a
                        recovery message.
                    </p>
                    <div className="grid min-w-0 gap-3 sm:grid-cols-3">
                        {measures.map(([key, label]) => (
                            <Field key={key} label={`${label} (%)`} error={form.errors[key]} className="min-w-0">
                                {({ id, describedBy, invalid }) => (
                                    <TextInput
                                        id={id}
                                        name={key}
                                        aria-describedby={describedBy}
                                        aria-invalid={invalid}
                                        className="min-h-11 min-w-0 motion-reduce:transition-none"
                                        type="number"
                                        inputMode="numeric"
                                        required
                                        min={0}
                                        max={100}
                                        value={form.data[key]}
                                        onChange={(event) => form.setData(key, event.target.value)}
                                    />
                                )}
                            </Field>
                        ))}
                    </div>
                    <div className="space-y-1 text-xs text-fg-muted">
                        <p>
                            CPU load per core and memory use must stay high for about 10 minutes. Disk takes about 5
                            minutes.
                        </p>
                        <p>
                            Alerts clear 5 points below the limit. Disk also warns below 2 GB free and needs 3 GB free
                            to clear.
                        </p>
                    </div>
                    <div className="flex flex-wrap items-center justify-between gap-2">
                        <Link
                            href="/notifications"
                            className="inline-flex min-h-11 items-center text-accent-fg hover:underline"
                        >
                            Notification channels
                        </Link>
                        <Button type="submit" variant="primary" className="min-h-11" loading={form.processing}>
                            Save limits
                        </Button>
                    </div>
                </form>
            </details>
        </Card>
    );
}

/**
 * The server's latest measurements (direction E): five KPI tiles, then CPU,
 * memory, disk and load over time, then the system rows with the
 * fix for each problem. Missing says "not measured", stale says so, and a
 * real zero stays a zero.
 */
function Health({
    metrics,
    server,
    waiting,
    limits,
    onFix,
    siteCount,
    week,
    range,
    setRange,
}: {
    metrics?: ServerMetrics | null;
    week?: MetricsWeek;
    range: ServerRange;
    setRange: (next: ServerRange) => void;
    server: ServerDetail;
    waiting?: ServerUpdates | null;
    limits?: ServerShowPageProps['metric_limits'];
    /** Opens the command dialog for a fix; missing when the viewer can't act on the server. */
    onFix?: (kind: FixKind) => void;
    siteCount: number;
}) {
    const [table, setTable] = useState(false);
    const { failed, retry } = useOnDemand(
        metrics && range === '7d' ? 'metrics_week' : undefined,
        range !== '7d' || week !== undefined,
    );
    const latest = metrics?.latest;
    const measured = useRef(latest?.captured_at);
    useEffect(() => {
        if (measured.current === latest?.captured_at) return;
        measured.current = latest?.captured_at;
        const readings = [
            ['CPU', latest?.cpu_percent],
            ['memory', latest?.mem_used_percent],
            ['disk', latest?.root_used_percent ?? latest?.disk_used_percent],
        ].flatMap(([name, value]) => (typeof value === 'number' ? [`${name} ${formatPercent(value)}`] : []));
        if (readings.length > 0) announce(`New readings: ${readings.join(', ')}.`);
    }, [latest]);
    if (!metrics) {
        return (
            <Card as="section" aria-labelledby="health-title">
                <CardHeader id="health-title" title="Health" icon="health" />
                <EmptyState
                    bare
                    art="metrics"
                    title="Not measured yet"
                    level="h3"
                    action={
                        <EmptyStateAction onClick={() => router.reload({ only: ['metrics', 'server'] })}>
                            Refresh readings
                        </EmptyStateAction>
                    }
                >
                    CPU, memory, disk and pending updates appear shortly after the server is ready.
                </EmptyState>
            </Card>
        );
    }
    const m = metrics.latest;
    const view = historyOf(metrics, week, range, table);
    const disk = m.root_used_percent ?? m.disk_used_percent;
    const noSwap = m.swap_total_bytes === 0;
    const { security_updates_pending: security, updates_pending: updates, services_need_restart: restarts } = m;
    const packages = m.reboot_required_packages ?? [];
    const errors = m.errors ?? [];
    const capturedAt = new Date(m.captured_at).getTime();
    const stale = Number.isFinite(capturedAt) && Date.now() - capturedAt > STALE_MS;
    const cpuTone = meterTone(m.cpu_percent);
    const memTone = meterTone(m.mem_used_percent);
    const diskTone = meterTone(disk);
    const loadHigh = typeof m.load_1m === 'number' && typeof m.cpus === 'number' && m.load_1m > m.cpus;
    const load = [m.load_1m, m.load_5m, m.load_15m];

    return (
        <section aria-labelledby="health-title" className="flex flex-col gap-3">
            <h2 id="health-title" className="sr-only">
                Health
            </h2>
            {stale && (
                <p className="rounded-md border border-attention-line bg-attention-muted px-3 py-2 text-[12.5px] text-attention-fg">
                    Sokmo couldn’t measure this server for a while, so these numbers may be out of date.
                </p>
            )}
            <div className="grid grid-cols-2 gap-2.5 sm:grid-cols-3 xl:grid-cols-5">
                <MetricKpi
                    label="CPU"
                    icon="cpu"
                    value={m.cpu_percent}
                    tone={cpuTone}
                    foot={m.cpus ? `across ${plural(m.cpus, 'core')}` : 'cores unknown'}
                />
                <MetricKpi
                    label="Memory"
                    icon="memory"
                    value={m.mem_used_percent}
                    tone={memTone}
                    foot={`${formatMemory(m.mem_used_bytes)} of ${formatMemory(m.mem_total_bytes)}`}
                />
                <MetricKpi
                    label="Disk /"
                    icon="disk"
                    value={disk}
                    tone={diskTone}
                    foot={freeOf(m.root_free_bytes, m.root_total_bytes)}
                />
                {typeof m.load_1m === 'number' ? (
                    <Kpi
                        label="Load 1m"
                        icon="bolt"
                        tone={loadHigh ? 'warn' : 'ok'}
                        value={m.load_1m}
                        format={formatLoad}
                        foot={[...load.slice(1).map(formatLoad), m.cpus ? plural(m.cpus, 'core') : null]
                            .filter(Boolean)
                            .join(' · ')}
                    />
                ) : (
                    <Kpi label="Load 1m" icon="bolt" value={null} foot="not measured" />
                )}
                <Kpi
                    label="Uptime"
                    icon="history"
                    tone={m.reboot_required ? 'warn' : 'ok'}
                    value={typeof m.uptime_seconds === 'number' ? formatDuration(m.uptime_seconds * 1000) : null}
                    foot={m.reboot_required ? 'reboot needed' : (m.kernel_running ?? 'kernel unknown')}
                    className="max-sm:col-span-2"
                />
            </div>

            <Card as="div" aria-labelledby="trend-title">
                <CardHeader
                    id="trend-title"
                    level="h3"
                    title={rangeWords[range]}
                    icon="history"
                    description={
                        <Time
                            at={m.captured_at}
                            prefix={stale ? 'stale: last measured ' : 'measured '}
                            className={stale ? 'font-medium text-attention-fg' : undefined}
                        />
                    }
                    actions={
                        <>
                            <RangeControl
                                label="Server history"
                                options={serverRanges}
                                value={range}
                                onChange={(next) => {
                                    setRange(next);
                                    announce(`Charts show the ${rangeWords[next].toLowerCase()}.`);
                                }}
                            />
                            <TableToggle on={table} onChange={setTable} />
                        </>
                    }
                />
                {range === '7d' && week?.since && Date.parse(week.since) > Date.parse(week.from) + HOUR && (
                    <p className="border-t border-line px-4 py-2.5 text-[12px] text-fg-muted">
                        Readings since {formatDateTime(week.since)}. Sokmo keeps 7 days.
                    </p>
                )}
                {failed && (
                    <p className="border-t border-line px-4 py-2.5 text-[12px] text-fg-muted">
                        Couldn’t load the last 7 days.{' '}
                        <button type="button" onClick={retry} className="tap-compact text-accent-fg hover:underline">
                            Try again
                        </button>
                    </p>
                )}
                <div className="grid grid-cols-1 gap-px rounded-b-lg border-t border-line bg-line md:grid-cols-2 [&>:last-child]:rounded-b-lg md:[&>:last-child]:rounded-bl-none md:[&>:nth-last-child(2)]:rounded-bl-lg">
                    <Trend
                        label="CPU load"
                        limit={limits?.cpu}
                        view={view}
                        pick="cpu_percent"
                        tone={cpuTone}
                        now={m.cpu_percent}
                    />
                    <Trend
                        label="Memory"
                        view={view}
                        limit={limits?.memory}
                        pick="mem_used_percent"
                        tone={memTone}
                        now={m.mem_used_percent}
                        note={
                            noSwap
                                ? 'no swap'
                                : `swap ${formatPercent(m.swap_used_percent)} · ${formatMemory(m.swap_used_bytes)} of ${formatMemory(m.swap_total_bytes)}`
                        }
                    />
                    <Trend
                        label="Disk"
                        view={view}
                        limit={limits?.disk}
                        pick="disk_used_percent"
                        tone={meterTone(m.disk_used_percent)}
                        now={m.disk_used_percent}
                        note={`inodes ${formatPercent(m.root_inodes_used_percent)}${
                            m.home_same_fs === false
                                ? ` · /home ${formatPercent(m.home_used_percent)}, ${formatBytes(m.home_free_bytes)} free`
                                : ''
                        }`}
                    />
                    <LoadTrend view={view} cpus={m.cpus} now={m.load_1m} high={loadHigh} />
                </div>
            </Card>

            <Card as="div" aria-labelledby="system-title">
                <CardHeader
                    id="system-title"
                    level="h3"
                    title="System"
                    icon="system"
                    description="reboots, updates and services"
                />
                <dl className="flex flex-col divide-y divide-line-muted border-t border-line">
                    {m.kernel_running && (
                        <InfoRow label="Kernel">
                            <span className="font-mono text-[12px] text-fg-2 [overflow-wrap:anywhere]">
                                {m.kernel_running}
                            </span>
                        </InfoRow>
                    )}
                    <InfoRow
                        label="Reboot"
                        action={
                            m.reboot_required && onFix ? (
                                <FixButton onClick={() => onFix('reboot')}>
                                    Reboot…
                                    {siteCount > 0 && (
                                        <span className="font-normal text-fg-muted">
                                            {' '}
                                            ({plural(siteCount, 'site')} down ~{formatDuration(40000)})
                                        </span>
                                    )}
                                </FixButton>
                            ) : undefined
                        }
                    >
                        {typeof m.reboot_required !== 'boolean' ? (
                            <Unknown label="Not measured" />
                        ) : m.reboot_required ? (
                            <span className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
                                <Badge tone="warn">
                                    <StatusMark tone="warn" pulse={false} />
                                    Reboot needed
                                </Badge>
                                {packages.length > 0 && (
                                    <span className="font-mono text-[11.5px] text-fg-muted [overflow-wrap:anywhere]">
                                        for {packages.slice(0, 3).join(', ')}
                                        {packages.length > 3 ? ` and ${packages.length - 3} more` : ''}
                                    </span>
                                )}
                            </span>
                        ) : (
                            <span className="text-fg-muted">Not needed</span>
                        )}
                    </InfoRow>
                    <InfoRow
                        label="Updates"
                        action={
                            onFix && (waiting && waiting.reason !== 'agent' ? waiting.waiting.length : updates) ? (
                                <FixButton onClick={() => onFix('updates')}>Install now…</FixButton>
                            ) : undefined
                        }
                    >
                        {waiting ? (
                            <UpdatesSummary updates={waiting} security={security} />
                        ) : typeof updates !== 'number' ? (
                            <Unknown label="Not measured" />
                        ) : updates === 0 ? (
                            <span className="text-fg-muted">No updates waiting</span>
                        ) : (
                            <span className="flex flex-wrap items-center gap-x-4 gap-y-1">
                                {Boolean(security) && (
                                    <Badge tone="bad">
                                        <StatusMark tone="bad" />
                                        {plural(security ?? 0, 'security update')} waiting
                                    </Badge>
                                )}
                                {updates > (security ?? 0) && (
                                    <span className="num text-[12px] text-fg-muted">
                                        {plural(updates - (security ?? 0), security ? 'other update' : 'update')}
                                    </span>
                                )}
                            </span>
                        )}
                    </InfoRow>
                    {waiting && waiting.old_files.length > 0 && (
                        <InfoRow
                            label="Old files"
                            action={
                                onFix ? (
                                    <RestartOldFiles
                                        serverId={server.id}
                                        serverName={server.name}
                                        rows={waiting.old_files}
                                    />
                                ) : undefined
                            }
                        >
                            <OldFilesSummary rows={waiting.old_files} />
                        </InfoRow>
                    )}
                    {Boolean(restarts) && (!waiting || waiting.reason === 'agent') && (
                        <InfoRow
                            label="Services"
                            action={
                                onFix ? (
                                    <FixButton onClick={() => onFix('services')}>Restart services…</FixButton>
                                ) : undefined
                            }
                        >
                            <Badge tone="warn">
                                <StatusMark tone="warn" pulse={false} />
                                {plural(restarts ?? 0, 'service')} on old files
                            </Badge>
                        </InfoRow>
                    )}
                </dl>
            </Card>

            {errors.length > 0 && (
                <Banner title="Some measurements couldn’t be read this time">
                    <ul className="list-disc pl-5 font-mono text-[11.5px] [overflow-wrap:anywhere]">
                        {errors.map((error) => (
                            <li key={error}>{error}</li>
                        ))}
                    </ul>
                </Banner>
            )}
        </section>
    );
}

/** A percentage as a KPI tile: amber from 80 %, red with an alarm outline from 90 %. */
function MetricKpi({
    label,
    value,
    tone,
    foot,
    icon,
}: {
    label: string;
    value: number | null | undefined;
    tone: Tone;
    foot: string;
    icon: IconName;
}) {
    if (value === null || value === undefined) {
        return <Kpi label={label} icon={icon} value={null} foot="not measured" />;
    }
    return (
        <Kpi
            label={label}
            icon={icon}
            tone={kpiTone[tone]}
            value={value}
            format={percentDigits}
            exact={formatPercent(value, 1)}
            unit="%"
            foot={tone === 'bad' ? `high · ${foot}` : foot}
            alarm={tone === 'bad'}
        />
    );
}

const CHART_H = 72;
const CHART_PAD = 8;

type ServerRange = (typeof serverRanges)[number];
type Reading = 'cpu_percent' | 'load_1m' | 'mem_used_percent' | 'disk_used_percent';

const HOUR = 3_600_000;
/** A reading comes every 5 minutes. One that is late or missing is not a hole. */
const READING_GAP = 12.5 * 60_000;

/** What all charts of the card share, and the points of one reading. */
interface History {
    points: (pick: Reading) => LinePoint[];
    /** Without it the readings are on their way. */
    ready: boolean;
    /** A day alone is told by the time, a week needs the date too. */
    time: (at: string) => string;
    chart: Pick<
        ComponentProps<typeof LineChart>,
        'from' | 'to' | 'since' | 'every' | 'gap' | 'high' | 'range' | 'table' | 'axis' | 'grid' | 'height' | 'padTop'
    >;
}

function historyOf(metrics: ServerMetrics, week: MetricsWeek | undefined, range: ServerRange, table: boolean): History {
    const shared = { range, table, axis: 'time', grid: true, height: CHART_H, padTop: CHART_PAD } as const;
    if (range === '7d') {
        const start = Date.parse(week?.from ?? metrics.at);
        return {
            ready: week !== undefined,
            time: formatDateTime,
            points: (pick) =>
                (week?.hours ?? []).map((hour, i) => ({
                    t: new Date(start + i * HOUR).toISOString(),
                    v: hour?.[pick]?.[0],
                    lo: hour?.[pick]?.[0],
                    hi: hour?.[pick]?.[1],
                    missing: hour ? 'not measured' : 'no data',
                })),
            chart: {
                ...shared,
                from: week?.from,
                to: week?.at,
                since: week?.since,
                every: HOUR,
                gap: READING_GAP,
                high: 'highest',
            },
        };
    }
    const start = Date.parse(metrics.at) - (range === '1h' ? 1 : 24) * HOUR;
    const series = metrics.series.filter((point) => Date.parse(point.captured_at) >= start);
    return {
        ready: true,
        time: formatTime,
        points: (pick) => series.map((point) => ({ t: point.captured_at, v: point[pick], missing: 'not measured' })),
        chart: {
            ...shared,
            from: new Date(start).toISOString(),
            to: metrics.at,
            since: metrics.since,
            gap: READING_GAP,
        },
    };
}

function peakOf(points: LinePoint[]) {
    let peak: { value: number; at: string } | null = null;
    for (const point of points) {
        const value = point.hi ?? point.v;
        if (typeof value === 'number' && (!peak || value > peak.value)) peak = { value, at: point.t! };
    }
    return peak;
}

/** Stands in for a chart, as tall as the chart and its times. */
function NoTrend({ view }: { view: History }) {
    const words = !view.ready
        ? 'Loading…'
        : Date.parse(view.chart.since ?? '') < Date.parse(view.chart.from ?? '')
          ? 'No readings in this time.'
          : 'Not enough history for a trend yet.';
    return (
        <p className="flex items-center text-[12px] text-fg-subtle" style={{ height: CHART_H + 18 }}>
            {words}
        </p>
    );
}

/** A chart cell: a tiny label and the figure now, the peak, the line, and the time axis. */
function TrendCell({
    label,
    now,
    peak,
    note,
    children,
}: {
    label: string;
    now: ReactNode;
    peak?: ReactNode;
    note?: string;
    children: ReactNode;
}) {
    return (
        <div className="flex min-w-0 flex-col gap-2 bg-panel px-4 pt-3 pb-3">
            <div className="flex min-w-0 flex-wrap items-baseline gap-x-3 gap-y-0.5">
                <span className="lbl">{label}</span>
                <span className="num text-[12.5px] font-medium text-fg">{now}</span>
                {peak && <span className="num ml-auto text-[11px] text-fg-subtle">{peak}</span>}
            </div>
            {children}
            {note && <p className="num text-[11px] text-fg-muted">{note}</p>}
        </div>
    );
}

function Trend({
    label,
    limit,
    view,
    pick,
    tone,
    now,
    note,
}: {
    label: string;
    view: History;
    limit?: number;
    pick: Exclude<Reading, 'load_1m'>;
    tone: Tone;
    now: number | null | undefined;
    note?: string;
}) {
    const points = view.points(pick).map((point) => ({
        ...point,
        status: { ok: 'Normal', warn: 'High', bad: 'Critical', neutral: undefined }[meterTone(point.v)],
    }));
    const enough = points.filter((point) => typeof point.v === 'number').length >= 2;
    const peak = enough ? peakOf(points) : null;
    const nowText = typeof now === 'number' ? formatPercent(now) : 'not known';
    return (
        <TrendCell
            label={label}
            now={typeof now === 'number' ? <Roll value={now} text={nowText} /> : <Unknown label="Not measured" />}
            peak={peak ? `peak ${formatPercent(peak.value)} ${view.time(peak.at)}` : undefined}
            note={note}
        >
            {enough ? (
                <LineChart
                    key={view.chart.every}
                    {...view.chart}
                    points={points}
                    label={`${label}, ${rangeWords[view.chart.range as ServerRange].toLowerCase()}: now ${nowText}${peak ? `, peak ${formatPercent(peak.value)} at ${view.time(peak.at)}` : ''}.`}
                    yMin={0}
                    yMax={100}
                    tone={lineTone[tone]}
                    threshold={limit ? { value: limit, label: `Alert at ${limit}%`, tone: 'bad' } : undefined}
                    format={formatPercent}
                />
            ) : (
                <NoTrend view={view} />
            )}
        </TrendCell>
    );
}

/** The load on its own scale, with the number of cores as its limit. */
function LoadTrend({
    view,
    cpus,
    now,
    high,
}: {
    view: History;
    cpus?: number | null;
    now: number | null | undefined;
    high: boolean;
}) {
    const points = view.points('load_1m').map((point) => ({
        ...point,
        status:
            cpus && typeof point.v === 'number'
                ? point.v > cpus
                    ? 'Above core count'
                    : 'Within core count'
                : undefined,
    }));
    const enough = points.filter((point) => typeof point.v === 'number').length >= 2;
    const peak = enough ? peakOf(points) : null;
    const nowText = typeof now === 'number' ? formatLoad(now) : 'not known';
    return (
        <TrendCell
            label="Load 1m"
            now={typeof now === 'number' ? <Roll value={now} text={nowText} /> : <Unknown label="Not measured" />}
            peak={peak ? `peak ${formatLoad(peak.value)} ${view.time(peak.at)}` : undefined}
        >
            {enough ? (
                <LineChart
                    key={view.chart.every}
                    {...view.chart}
                    points={points}
                    label={`Load, ${rangeWords[view.chart.range as ServerRange].toLowerCase()}: now ${nowText}${peak ? `, peak ${formatLoad(peak.value)} at ${view.time(peak.at)}` : ''}.`}
                    yMin={0}
                    tone={high ? 'warn' : 'info'}
                    threshold={cpus ? { value: cpus, label: `${plural(cpus, 'core')} busy`, tone: 'warn' } : undefined}
                    format={formatLoad}
                />
            ) : (
                <NoTrend view={view} />
            )}
        </TrendCell>
    );
}

/** A label and its value on one row of a panel, with the fix for it at the end of the row. */
function InfoRow({ label, children, action }: { label: string; children: ReactNode; action?: ReactNode }) {
    return (
        // One line on every width: label, value, and the fix button at the end (it wraps under when it must).
        <div className="flex min-h-11 items-center gap-3 px-4 py-2 transition-colors duration-100 hover:bg-hover sm:min-h-12 sm:gap-4">
            <dt className="lbl w-20 shrink-0 sm:w-28">{label}</dt>
            <dd className="flex min-w-0 flex-1 flex-wrap items-center justify-between gap-x-4 gap-y-2 text-[13px]">
                <span className="min-w-0">{children}</span>
                {action}
            </dd>
        </div>
    );
}

/** The quiet button at the end of a problem row. */
function FixButton({ onClick, children }: { onClick: () => void; children: ReactNode }) {
    return (
        <Button variant="default" size="sm" onClick={onClick} aria-haspopup="dialog">
            {children}
        </Button>
    );
}

/** Turning reboots off is harmless and easy to reverse, so it happens at once and offers Undo. */
function setReboots(server: ServerDetail, on: boolean, onBusy: (busy: boolean) => void, toast?: number) {
    const word = on ? 'on' : 'off';
    const report = visitToast({
        id: toast,
        loading: `Turning automatic reboots ${word}…`,
        failed: `Couldn’t turn automatic reboots ${word}. Try again.`,
        action: on ? undefined : { label: 'Undo', onSelect: (id) => setReboots(server, true, onBusy, id) },
    });
    router.post(
        `/servers/${server.id}/maintenance`,
        { operation: on ? 'enable_reboots' : 'disable_reboots' },
        {
            preserveScroll: true,
            onStart: () => {
                onBusy(true);
                report.onStart();
            },
            onError: report.onError,
            onFinish: () => {
                onBusy(false);
                report.onFinish();
            },
        },
    );
}

function Maintenance({
    server,
    canManage,
    sites,
    postgresOld = false,
}: {
    server: ServerDetail;
    canManage: boolean;
    sites: SiteUnit[];
    /** PostgreSQL still runs files that an update replaced. */
    postgresOld?: boolean;
}) {
    const [busy, setBusy] = useState(false);
    /** The last change reports in its toast, so its error is not repeated here. */
    const [toasted, setToasted] = useState(false);
    const errors = usePage().props.errors as Record<string, string | undefined> | undefined;
    const enrolled = server.ssh_user === 'sokmo' && !server.public_key && !server.switching_agent;
    function apply(operation: 'enable_reboots' | 'restart_postgres') {
        router.post(
            `/servers/${server.id}/maintenance`,
            { operation },
            {
                preserveScroll: true,
                onStart: () => setBusy(true),
                onFinish: () => setBusy(false),
            },
        );
    }
    return (
        <Card>
            <CardHeader icon="settings" title="Server maintenance" description="Update windows and service restarts" />
            <div className="divide-y divide-line border-t border-line px-4 text-ui text-fg">
                {server.tuning_error && (
                    <Banner tone="warning" title="Some server settings need attention">
                        <span className="block font-mono whitespace-pre-wrap [overflow-wrap:anywhere]">
                            {server.tuning_error}
                        </span>
                        Review the listed settings with your server administrator. Sokmo retries every hour.
                    </Banner>
                )}
                <div className="flex flex-wrap items-center gap-x-3 gap-y-2 py-3">
                    <div className="min-w-0 flex-[1_1_180px]">
                        <p className="flex flex-wrap items-center gap-2 font-medium">
                            Automatic reboots
                            <StatusChip tone={server.reboot_window ? 'ok' : 'muted'}>
                                {server.reboot_window ? 'On' : 'Off'}
                            </StatusChip>
                        </p>
                        <p className="mt-1 text-xs text-fg-muted">
                            {enrolled
                                ? server.reboot_window
                                    ? 'At 03:30 server time when security updates require a restart.'
                                    : 'Restart the server yourself after updates that need it, or let Ubuntu do it at 03:30 server time.'
                                : 'Available after switching to the Sokmo agent.'}
                        </p>
                    </div>
                    {canManage && enrolled && (
                        <ConfirmButton
                            immediate={server.reboot_window}
                            question={`Turn on automatic reboots for ${server.name}?`}
                            description={
                                <>
                                    Ubuntu may restart at 03:30 server time after a kernel or security update.
                                    {sites.length > 0 && (
                                        <p className="mt-2 [overflow-wrap:anywhere]">
                                            Briefly offline ·{' '}
                                            {sites.map((site) => `${site.name} (${site.domain})`).join(', ')}
                                        </p>
                                    )}
                                </>
                            }
                            confirmLabel="Turn on"
                            busy={busy}
                            onConfirm={() => {
                                setToasted(server.reboot_window);
                                if (server.reboot_window) setReboots(server, false, setBusy);
                                else apply('enable_reboots');
                            }}
                            srLabel="automatic reboots"
                        >
                            {server.reboot_window ? 'Turn off' : 'Turn on'}
                        </ConfirmButton>
                    )}
                </div>
                {(server.postgres_restart_pending || postgresOld) && (
                    <div className="flex flex-wrap items-center gap-3 py-3">
                        <div className="flex-[1_1_180px]">
                            <RuntimeChip runtime="postgresql" />
                            <p className="mt-1 text-xs text-attention-fg">
                                {server.postgres_restart_pending
                                    ? 'Restart needed to apply database settings.'
                                    : 'Restart needed to use the files of the last update.'}
                            </p>
                        </div>
                        {enrolled && canManage && (
                            <RestartPostgresButton
                                serverName={server.name}
                                busy={busy}
                                onConfirm={() => {
                                    setToasted(false);
                                    apply('restart_postgres');
                                }}
                            />
                        )}
                    </div>
                )}
                {!canManage && <ReadOnlyNote>Only owners and admins can change maintenance settings.</ReadOnlyNote>}
                <FormAlert title="Couldn’t apply the change" messages={[toasted ? null : errors?.operation]} />
            </div>
        </Card>
    );
}

function VerifyHostKey({ server }: { server: ServerDetail }) {
    const form = useForm({ fingerprint: '' });
    return (
        <form
            className="grid gap-3 text-ui"
            onSubmit={(event) => {
                event.preventDefault();
                form.post(`/servers/${server.id}/host-key`, { preserveScroll: true });
            }}
        >
            <p className="prose-width">
                Before Sokmo logs in, run this on the server’s console through your provider. Paste the part starting
                with SHA256 below.
            </p>
            <CommandBox value={FINGERPRINT_COMMAND} label="Copy command" />
            <Field label="Ed25519 host key fingerprint" error={form.errors.fingerprint}>
                {({ id, describedBy, invalid }) => (
                    <TextInput
                        id={id}
                        aria-describedby={describedBy}
                        aria-invalid={invalid}
                        required
                        autoComplete="off"
                        spellCheck={false}
                        placeholder="SHA256:…"
                        value={form.data.fingerprint}
                        onChange={(event) => form.setData('fingerprint', event.target.value)}
                    />
                )}
            </Field>
            <ActionBar>
                <Button type="submit" variant="primary" loading={form.processing}>
                    Verify host key
                </Button>
            </ActionBar>
        </form>
    );
}

function HostKeyCard({ server, mismatch }: { server: ServerDetail; mismatch: boolean }) {
    const owner = usePermissions().role === 'owner';
    const fingerprint = server.host_key_fingerprint;

    return (
        <Card
            as="section"
            id="host-key"
            aria-labelledby="host-key-title"
            className={cn('scroll-mt-6', mismatch && 'border-danger-line')}
        >
            <CardHeader
                id="host-key-title"
                title="SSH host key"
                icon="ssh-key"
                description={fingerprint && !mismatch ? 'checked on every connection' : undefined}
                actions={
                    fingerprint && !mismatch ? (
                        <Time
                            at={server.host_key_trusted_at}
                            mode="date"
                            prefix="trusted "
                            fallback="trusted"
                            className="font-mono text-[11px] text-fg-muted"
                        />
                    ) : undefined
                }
            />
            <div className="flex flex-col gap-3 border-t border-line px-4 py-3.5">
                {mismatch && (
                    <div role="alert">
                        <Banner tone="danger" title="The server showed a different key, so Sokmo refused to connect.">
                            <p className="leading-relaxed">
                                Either the server was rebuilt or got new host keys, or someone is sitting between Sokmo
                                and the server. Don’t re-trust until you know which.
                            </p>
                            <ol className="mt-2 flex list-decimal flex-col gap-1.5 pl-5 leading-relaxed">
                                <li>
                                    On the server’s own console (your provider’s web console, not SSH), run:
                                    <div className="mt-1.5">
                                        <CommandBox value={FINGERPRINT_COMMAND} label="Copy command" />
                                    </div>
                                </li>
                                <li>
                                    If you rebuilt the server, re-trust its key with the button below. If you didn’t,
                                    stop and find out why the key changed.
                                </li>
                                <li>
                                    {server.connection && !server.provision_started
                                        ? 'Get a new command.'
                                        : 'Retry provisioning, or the deploy that failed.'}
                                </li>
                            </ol>
                        </Banner>
                    </div>
                )}

                {fingerprint ? (
                    <div className="flex flex-col gap-1.5">
                        <span id="fingerprint-label" className="lbl">
                            {mismatch ? 'The key Sokmo trusts' : 'Fingerprint'}
                        </span>
                        <div className="flex flex-wrap items-start gap-2">
                            <code
                                aria-labelledby="fingerprint-label"
                                className="min-w-0 flex-[1_1_260px] select-all rounded-md border border-line bg-code px-3 py-2 font-mono text-[11.5px] leading-relaxed break-all text-code-fg"
                            >
                                {fingerprint}
                            </code>
                            <CopyButton value={fingerprint} label="Copy" />
                        </div>
                        {!mismatch && (
                            <p className="text-[12px] text-fg-muted">
                                If the server ever shows a different key, Sokmo stops and connects to nothing.
                            </p>
                        )}
                    </div>
                ) : owner ? (
                    <VerifyHostKey key={server.id + server.ip_address + server.ssh_port} server={server} />
                ) : (
                    <ReadOnlyNote>An owner must verify the SSH host key before Sokmo can connect.</ReadOnlyNote>
                )}
            </div>

            {/* On a mismatch the re-trust is the fix, so it stays here; otherwise it lives in the danger zone. */}
            {fingerprint && mismatch && (
                <div className="flex flex-col items-start gap-2.5 border-t border-line px-4 py-3.5">
                    {owner ? (
                        <RetrustButton server={server} mismatch />
                    ) : (
                        <ReadOnlyNote>Only owners can re-trust a host key.</ReadOnlyNote>
                    )}
                </div>
            )}
        </Card>
    );
}

/**
 * Forgets the pinned host key, after a dialog that says why that is dangerous.
 * Marked `data-retrust` so the header menu can bring focus to it.
 */
function RetrustButton({ server, mismatch }: { server: ServerDetail; mismatch: boolean }) {
    const pageErrors = usePage().props.errors as Record<string, string | undefined> | undefined;
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);

    function retrust() {
        router.delete(`/servers/${server.id}/host-key`, {
            preserveScroll: true,
            onStart: () => {
                setBusy(true);
                setError(null);
            },
            onError: (errors) => setError(Object.values(errors)[0] ?? 'Couldn’t forget the host key.'),
            onFinish: () => setBusy(false),
        });
    }

    return (
        <div data-retrust className="ml-auto flex flex-col items-end gap-2.5">
            <FormAlert title="Couldn’t re-trust it" messages={[error, pageErrors?.server]} />
            <ConfirmButton
                icon="firewall"
                variant={mismatch ? 'primary' : 'danger'}
                question="Re-trust this server’s host key?"
                description={
                    <>
                        <span className="block">
                            Only do this if you rebuilt the server or changed its host keys on purpose.
                        </span>
                        <span className="mt-2 block">
                            Sokmo stops connecting until you verify the new fingerprint or run a new connect command.
                        </span>
                        <span className="mt-2 block">
                            Check the fingerprint on the server’s console first:{' '}
                            <code className="font-mono text-meta text-fg [overflow-wrap:anywhere]">
                                {FINGERPRINT_COMMAND}
                            </code>
                        </span>
                    </>
                }
                confirmLabel="Forget the old key"
                busyLabel="Forgetting…"
                onConfirm={retrust}
                busy={busy}
            >
                Re-trust host key
            </ConfirmButton>
        </div>
    );
}

/** Takes the server off the panel, after a dialog that says the machine keeps running. */
function RemoveServerButton({ server, disabled }: { server: ServerDetail; disabled: boolean }) {
    const pageErrors = usePage().props.errors as Record<string, string | undefined> | undefined;
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);

    function remove() {
        router.delete(`/servers/${server.id}`, {
            onStart: () => {
                setBusy(true);
                setError(null);
            },
            onError: (errors) => setError(Object.values(errors)[0] ?? 'Couldn’t remove the server.'),
            onFinish: () => setBusy(false),
        });
    }

    return (
        <div className="flex flex-col items-start gap-2.5">
            <FormAlert title="Couldn’t remove it" messages={[error, pageErrors?.server]} />
            <ConfirmButton
                icon="server"
                variant="danger"
                disabled={disabled}
                question={`Remove ${server.name} from Sokmo?`}
                description={
                    <>
                        <span className="block">
                            Sokmo forgets this server: its setup steps, metrics and the SSH key it made for it.
                        </span>
                        {server.droplet?.may_still_run && (
                            <strong className="mt-2 block prose-width font-medium text-fg">
                                This does not delete the droplet. DigitalOcean bills you until you delete it there.
                            </strong>
                        )}
                        {server.droplet && !server.droplet.may_still_run ? (
                            <span className="mt-2 block">There is no droplet, so nothing is left to pay for.</span>
                        ) : (
                            <span className="mt-2 block prose-width">
                                The server itself keeps running, and its root account still accepts that key. Delete the
                                server at its provider, or remove the key from root’s authorized_keys, if you are done
                                with it.
                            </span>
                        )}
                    </>
                }
                confirmLabel="Remove server"
                busyLabel="Removing…"
                onConfirm={remove}
                busy={busy}
            >
                Remove server
            </ConfirmButton>
        </div>
    );
}

const NAMED_SITES = 5;

/** Takes a server that stopped answering off the panel, together with its sites. */
function ForgetServer({ server, sites, disabled }: { server: ServerDetail; sites: SiteUnit[]; disabled: boolean }) {
    const pageErrors = usePage().props.errors as Record<string, string | undefined> | undefined;
    const [open, setOpen] = useState(false);
    const form = useForm({ confirmation: '' });
    const errors = form.errors as Record<string, string | undefined>;
    const confirmed = form.data.confirmation === server.name;

    function close() {
        setOpen(false);
        form.reset();
        form.clearErrors();
    }
    function submit(event: FormEvent) {
        event.preventDefault();
        if (!confirmed || form.processing) return;
        form.delete(`/servers/${server.id}`);
    }

    return (
        <div className="flex flex-col items-start gap-2.5">
            {!open && <FormAlert title="Couldn’t remove it" messages={[pageErrors?.server]} />}
            <Button variant="danger" disabled={disabled} onClick={() => setOpen(true)}>
                Remove server
            </Button>
            <Dialog
                open={open}
                locked={form.processing}
                onClose={close}
                title={`Remove ${server.name} from Sokmo?`}
                description="Only the records in Sokmo go. If this server still runs, its sites, databases and keys stay on it."
            >
                <form
                    className="grid gap-3 text-ui [overflow-wrap:anywhere]"
                    onSubmit={submit}
                    aria-busy={form.processing}
                >
                    {sites.length > 0 && (
                        <div>
                            <p>{plural(sites.length, 'site')} on this server will go too, with all history:</p>
                            <ul className="mt-1 list-disc space-y-1 pl-4">
                                {sites.slice(0, NAMED_SITES).map((site) => (
                                    <li key={site.id}>{site.domain}</li>
                                ))}
                                {sites.length > NAMED_SITES && (
                                    <li>and {plural(sites.length - NAMED_SITES, 'other site')}</li>
                                )}
                            </ul>
                        </div>
                    )}
                    <Field label={`Type ${server.name} to confirm`}>
                        {({ id }) => (
                            <TextInput
                                id={id}
                                data-autofocus
                                value={form.data.confirmation}
                                autoComplete="off"
                                disabled={form.processing}
                                onChange={(event) => form.setData('confirmation', event.target.value)}
                            />
                        )}
                    </Field>
                    <FormAlert messages={[errors.confirmation, errors.server]} />
                    <ActionBar cancel={close} busy={form.processing}>
                        <Button
                            type="submit"
                            variant="destructive"
                            disabled={!confirmed || form.processing}
                            loading={form.processing}
                            loadingText="Removing…"
                        >
                            Remove server
                        </Button>
                    </ActionBar>
                </form>
            </Dialog>
        </div>
    );
}

/** The number of an instruction, in a small ring like the timeline's markers. */
function StepNumber({ n }: { n: number }) {
    return (
        <span
            aria-hidden="true"
            className="num grid size-[22px] shrink-0 place-items-center rounded-full border border-line-strong text-[11px] font-medium text-fg-2"
        >
            {n}
        </span>
    );
}

/** A disclosure row that reads like a box header, with a turning chevron. */
function Summary({ children }: { children: ReactNode }) {
    return (
        <summary className="focus-inset flex min-h-11 cursor-pointer list-none items-center gap-2 rounded-lg px-4 py-2 text-ui font-medium text-fg-2 hover:bg-hover hover:text-fg [&::-webkit-details-marker]:hidden">
            <ChevronRight
                size={14}
                aria-hidden="true"
                className="ui-chevron shrink-0 text-fg-subtle group-open:rotate-90"
            />
            {children}
        </summary>
    );
}

function InlineCode({ children }: { children: ReactNode }) {
    return (
        <code className="rounded-[4px] border border-line bg-subtle px-1 py-px font-mono text-[11.5px] text-fg [overflow-wrap:anywhere]">
            {children}
        </code>
    );
}

/** What someone without owner or admin rights sees in place of a hidden action. */
function ReadOnlyNote({ children }: { children: ReactNode }) {
    return (
        <Banner tone="info" className="w-full">
            {children}
        </Banner>
    );
}

function PublicKey({ value }: { value: string }) {
    return <CommandBox value={value.trim()} label="Copy key" />;
}

function ConnectionStatus({
    server,
    reveal,
    expired = false,
}: {
    server: ServerDetail;
    reveal: boolean;
    expired?: boolean;
}) {
    const checks = connectionChecks(server);
    const state = server.connection;
    return (
        <Context icon="health" title="Connection checks">
            <div role="status">
                {state?.failures.length ? (
                    <Banner tone="warning" title="Fix these checks first">
                        <ul className="list-disc pl-4">
                            {state.failures.map((hint) => (
                                <li key={hint}>{hint}</li>
                            ))}
                        </ul>
                    </Banner>
                ) : state?.reported ? (
                    <p className="text-success-fg">Server checks passed · {server.ip_address}</p>
                ) : state?.active && !expired ? (
                    <p>Waiting for the server to report its operating system, memory and free disk space.</p>
                ) : (
                    <p>No active command.</p>
                )}
            </div>
            {checks.length > 0 && (
                <StepChecklist items={checks} reveal={reveal ? checks.length : 0} className="-mx-4" />
            )}
            <ol className="list-decimal space-y-2 border-t border-line pt-3 pl-4">
                <li>Confirm you can get back in through SSH or the provider console.</li>
                <li>
                    Start setup to configure the firewall and install{' '}
                    {[
                        server.role !== 'app' && ['PostgreSQL', server.postgres_version].filter(Boolean).join(' '),
                        server.role !== 'database' && 'Caddy',
                        'the Sokmo agent',
                    ]
                        .filter(Boolean)
                        .join(', ')}
                    .
                </li>
                {server.role !== 'database' && <li>Once the agent is connected, add your first site.</li>}
            </ol>
        </Context>
    );
}
function Waiting({ server, reveal }: { server: ServerDetail; reveal: boolean }) {
    const [command, setCommand] = useState(() => commandFor(server.id));
    const now = useNow(10000);
    const [error, setError] = useState('');
    const renew = useHttp<Record<string, never>, InstallCommand>({});
    useEffect(() => {
        handoff();
    }, []);
    const state = server.connection;
    if (!state) return null;
    const minutes = Math.floor((Date.parse(state.expires_at) - now) / 60000);
    const expired = Date.parse(state.expires_at) <= now;
    const currentCommand = command?.expires_at === state.expires_at ? command : undefined;
    async function replace() {
        setError('');
        try {
            const next = await renew.post(`/servers/${server.id}/connect`);
            setCommand(next);
            router.reload({ only: ['server'] });
        } catch {
            setError('Couldn’t get a new command. Reload the page and try again.');
        }
    }
    return (
        <FormLayout aside={<ConnectionStatus server={server} reveal={reveal} expired={expired} />}>
            <Card>
                <CardHeader icon="terminal" title="Install command" description={server.name} />
                <div className="grid min-w-0 grid-cols-1 gap-3 p-5 text-ui">
                    {state.active && !expired ? (
                        <>
                            {state.reported ? (
                                <p>After fixing the checks, run the same command again.</p>
                            ) : currentCommand ? (
                                <p>
                                    Run it on your new server as root, or as a user with sudo. You can paste it in your
                                    provider&apos;s web console.
                                </p>
                            ) : (
                                <p>Already ran the command? Leave this page open. Otherwise, get a new one.</p>
                            )}
                            {currentCommand && (
                                <div className="grid gap-1">
                                    <CommandBox value={currentCommand.command} label="Copy" primary />
                                    <details>
                                        <summary className="w-fit cursor-pointer py-1 text-xs text-fg-muted hover:text-fg">
                                            No curl? Use wget instead
                                        </summary>
                                        <CommandBox value={currentCommand.wget_command} label="Copy" />
                                    </details>
                                </div>
                            )}
                            <p role="status" className="flex flex-wrap items-center gap-x-2">
                                {/* A slow pulse says the page is listening, not stuck. */}
                                <i
                                    aria-hidden="true"
                                    className="size-2 shrink-0 animate-pulse-dot rounded-full bg-attention-fg motion-reduce:animate-none"
                                />
                                Waiting for your server…
                                <span className="text-fg-muted">
                                    Token expires in {minutes > 0 ? formatDuration(minutes * 60000) : '<1\u00a0min'}
                                </span>
                            </p>
                        </>
                    ) : (
                        <p role="status">{expired ? 'Token expired' : 'This command is no longer valid.'}</p>
                    )}
                    <ActionBar cancel="/servers" busy={renew.processing}>
                        <Button
                            variant={currentCommand && state.active && !expired ? 'default' : 'primary'}
                            loading={renew.processing}
                            onClick={replace}
                        >
                            Get a new command
                        </Button>
                    </ActionBar>
                    {error && <FormAlert messages={[error]} />}
                </div>
                {!state.reported && !server.droplet && (
                    <details className="group border-t border-line">
                        <Summary>Can&apos;t run commands on it? Add Sokmo&apos;s key by hand</Summary>
                        <div className="grid gap-3 px-4 pb-4 text-ui">
                            <p>Enter the IP address and SSH port. This cancels the command.</p>
                            <ActionBar>
                                <EditServer server={server} manual />
                            </ActionBar>
                        </div>
                    </details>
                )}
                {state.host_changed && server.host_key_fingerprint && <HostKeyCard server={server} mismatch />}
                <details className="group border-t border-line">
                    <Summary>Server options</Summary>
                    <div className="flex justify-end gap-2 px-4 pb-4">
                        <EditServer server={server} />
                        <RemoveServerButton server={server} disabled={false} />
                    </div>
                </details>
            </Card>
        </FormLayout>
    );
}
function EditServer({ server, manual = false }: { server: ServerDetail; manual?: boolean }) {
    const [open, setOpen] = useState(false);
    const waiting = server.status === 'waiting';
    const roleOnly = waiting && !manual && server.ip_address === '0.0.0.0';
    const form = useForm({
        role: server.role,
        name: server.name,
        provider: server.provider,
        ip_address: manual && server.ip_address === '0.0.0.0' ? '' : server.ip_address,
        ssh_port: String(server.ssh_port),
    });
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const close = () => {
        setOpen(false);
        form.reset();
        form.clearErrors();
    };
    return (
        <>
            <Button size="sm" variant="default" onClick={() => setOpen(true)}>
                {manual ? 'Enter server details' : roleOnly ? 'Edit role' : waiting ? 'Edit' : 'Edit provider'}
            </Button>
            <Dialog open={open} title="Edit server" onClose={close} locked={form.processing}>
                <form
                    ref={formRef}
                    noValidate
                    className="grid gap-4"
                    onSubmit={(event) => {
                        event.preventDefault();
                        form.transform((data) => (roleOnly ? { ...data, provider: undefined } : data));
                        form.put(`/servers/${server.id}`, {
                            onError: focusError,
                            onSuccess: () => {
                                form.setDefaults();
                                setOpen(false);
                            },
                        });
                    }}
                >
                    {waiting && (
                        <RoleChoices
                            value={form.data.role}
                            onChange={(role) => form.setData('role', role)}
                            error={form.errors.role}
                        />
                    )}
                    {!roleOnly && (
                        <Field label="Provider" error={form.errors.provider}>
                            {({ id, describedBy, invalid }) => (
                                <div className="relative w-fit">
                                    <ProviderMark
                                        provider={form.data.provider}
                                        size={16}
                                        className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2"
                                    />
                                    <Select
                                        id={id}
                                        name="provider"
                                        aria-describedby={describedBy}
                                        aria-invalid={invalid}
                                        className="pl-9"
                                        value={form.data.provider}
                                        onChange={(e) =>
                                            form.setData('provider', e.target.value as ServerDetail['provider'])
                                        }
                                    >
                                        {providerChoices.map((choice) => (
                                            <option key={choice} value={choice}>
                                                {providerName(choice)}
                                            </option>
                                        ))}
                                    </Select>
                                </div>
                            )}
                        </Field>
                    )}
                    {waiting &&
                        !roleOnly &&
                        (
                            [
                                ['name', 'Name'],
                                ['ip_address', 'IP address'],
                                ['ssh_port', 'SSH port'],
                            ] as const
                        ).map(([key, label]) => (
                            <Field key={key} label={label} error={form.errors[key]}>
                                {({ id, describedBy, invalid }) => (
                                    <TextInput
                                        id={id}
                                        aria-describedby={describedBy}
                                        aria-invalid={invalid}
                                        type={key === 'ssh_port' ? 'number' : 'text'}
                                        required
                                        value={form.data[key]}
                                        onChange={(e) => form.setData(key, e.target.value)}
                                    />
                                )}
                            </Field>
                        ))}
                    <FormAlert
                        messages={Object.entries(form.errors)
                            .filter(([key]) => key === 'server')
                            .map(([, value]) => value)}
                    />
                    <ActionBar>
                        <Button size="sm" variant="default" onClick={close} disabled={form.processing}>
                            Cancel
                        </Button>
                        <Button size="sm" type="submit" loading={form.processing}>
                            Save changes
                        </Button>
                    </ActionBar>
                </form>
            </Dialog>
        </>
    );
}

function ServerProject({ server, manage }: { server: ServerDetail; manage: boolean }) {
    const { projects = [] } = usePage().props;
    const project = projects.find((p) => p.id === server.project_id);
    const [open, setOpen] = useState(false);
    if (!project || projects.length < 2) return null;
    const name = `Project · ${project.name}`;
    if (!manage) return <span className="max-w-full truncate text-ui text-fg-muted">{name}</span>;
    return (
        <>
            <Button
                variant="default"
                className="max-w-full min-w-0 sm:max-w-56 [&>span]:min-w-0"
                aria-label={`Move server from ${project.name}`}
                onClick={() => setOpen(true)}
            >
                {/* The padding leaves room below the letters, which `truncate` would cut off. */}
                <span className="-my-1 block truncate py-1">{name}</span>
            </Button>
            <MoveToProject
                open={open}
                onClose={() => setOpen(false)}
                kind="server"
                items={[server]}
                from={project.id}
            />
        </>
    );
}
