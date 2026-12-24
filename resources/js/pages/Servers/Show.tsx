import { router, useForm, useHttp, usePage, Link } from '@inertiajs/react';
import { useEffect, useRef, useState } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { StateLabel } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Checkbox } from '@/components/Checkbox';
import { CommandBox } from '@/components/CommandBox';
import { Dialog } from '@/components/Dialog';
import { DropletProgress, dropletSteps } from '@/components/DropletProgress';
import { NextStep } from '@/components/FirstRun';
import { Banner, FormAlert } from '@/components/FormAlert';
import { Plus } from '@/components/icons';
import { partName, ProviderChip, providerName } from '@/components/icons/Chips';
import { ServerAddress } from '@/components/ServerAddress';
import { copyText, Ident, sshCommand } from '@/components/Ident';
import { Menu, type MenuItem } from '@/components/Menu';
import { PageHeader } from '@/components/PageHeader';
import { PartPicker } from '@/components/PartPicker';
import { DetailsToggle } from '@/components/PhoneRows';
import { Access } from '@/components/server/Access';
import { InlineCode, PublicKey, ReadOnlyNote, Summary } from '@/components/server/bits';
import { EditServer, ServerProject, useServerProject } from '@/components/server/EditServer';
import { FixDialog, type FixKind } from '@/components/server/FixDialog';
import { focusRetrust, HostKeyCard } from '@/components/server/HostKey';
import { NoSites, Overview } from '@/components/server/Overview';
import { ServerBackups } from '@/components/server/ServerBackups';
import { ServerDatabases } from '@/components/server/ServerDatabases';
import { ServerLogs } from '@/components/server/ServerLogs';
import { openAll, ServerScope, useHasOthers } from '@/components/server/ServerScope';
import { RemoveServer, RemoveServerButton } from '@/components/server/RemoveServer';
import { askForProgram } from '@/components/server/ServerPrograms';
import { ServerSites } from '@/components/server/ServerSites';
import { Settings } from '@/components/server/Settings';
import { Updates } from '@/components/server/Updates';
import { RoleChip } from '@/components/ServerRole';
import { SetupBar } from '@/components/ServerRack';
import { SitesList } from '@/components/SitesList';
import { SshKeyFields } from '@/components/SshKeyFields';
import { StepChecklist, type ChecklistItem } from '@/components/Steps';
import { Time } from '@/components/Time';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { useLivePoll } from '@/hooks/useLivePoll';
import { useNow } from '@/hooks/useNow';
import { usePermissions } from '@/hooks/usePermissions';
import { useServerSwitcher } from '@/hooks/useServerSwitcher';
import { useWide } from '@/hooks/useWide';
import { Context, FormLayout } from '@/layouts/FormLayout';
import { cn } from '@/lib/cn';
import { addProgramHref, hasSecondProgram, programNames } from '@/lib/databasePrograms';
import { formatDuration, formatList, formatServerSize, plural } from '@/lib/format';
import { isHostKeyMismatch } from '@/lib/hostKey';
import { commandFor, handoff, type InstallCommand } from '@/lib/installCommand';
import { newDatabaseHref, partLabel, serverParts, tabHref } from '@/lib/serverParts';
import { serverAnswer } from '@/lib/serverState';
import { lookFor, provisionLabels, serverStatus, type StatusLook } from '@/lib/status';
import type { FoundRootKey, ProvisionStep, ServerDetail, SiteRow } from '@/types/models';
import type { ServerShowPageProps, ServerTab } from '@/types/pages';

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
            started_at: step.started_at,
            duration_ms: step.duration_ms,
            output: step.output,
        }));
}

/** A one-liner to paste in a root shell on the new server. */
function authorizeCommand(key: string): string {
    const quoted = `'${key.trim().replace(/'/g, `'\\''`)}'`;
    return `mkdir -p /root/.ssh && chmod 700 /root/.ssh && touch /root/.ssh/authorized_keys && chmod 600 /root/.ssh/authorized_keys && (grep -Fqx ${quoted} /root/.ssh/authorized_keys || printf '\\n%s\\n' ${quoted} >> /root/.ssh/authorized_keys)`;
}

/** Where a part of the page is now, for links from before the tabs. */
const moved: Record<string, ServerTab> = {
    '#system-title': 'updates',
    '#host-key': 'access',
    '#remove-server': 'settings',
};

function useOldPlaces(id: string, tab: ServerTab | null) {
    useEffect(() => {
        if (tab !== 'overview') return;
        function go() {
            const place = moved[location.hash];
            if (place) router.visit(tabHref(id, place) + location.hash, { replace: true });
        }
        go();
        window.addEventListener('hashchange', go);
        return () => window.removeEventListener('hashchange', go);
    }, [id, tab]);
}

/*
 * One server: its state, address and buttons, and under them the tabs. While
 * it is set up, or its host key is not known, there are no tabs: the page has
 * the one thing to do on top, and the steps as a timeline.
 */
export default function ServersShow(page: ServerShowPageProps) {
    const { server, steps = [], sites, databases = [], database_sizes, disk, can_manage } = page;
    const tab = page.tab ?? null;
    useOldPlaces(server.id, tab);
    const pageErrors = usePage().props.errors as Record<string, string | undefined> | undefined;
    const [starting, setStarting] = useState(false);
    const [facts, setFacts] = useState(false);
    const [confirmedAddress, setConfirmedAddress] = useState<string | null>(null);
    const address = `${server.ip_address}:${server.ssh_port}`;
    const consoleAccess = confirmedAddress === address;
    const [startError, setStartError] = useState<string | null>(null);
    /** The server-side fix whose command dialog is open. */
    const [fix, setFix] = useState<FixKind | null>(null);
    const canManage = can_manage === true;
    const project = <ServerProject key={server.id} server={server} manage={canManage} />;
    const inProject = useServerProject(server);
    const { role } = usePermissions();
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
        2000,
        // Once it is set up, `tab` brings the pages of the server.
        ['server', 'steps', 'sites', 'databases', 'fleet', 'tab'],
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
    const switcher = useServerSwitcher(server, tab);
    const answer = serverAnswer(server, sites, disk, page.reading);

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
    const hasOthers = useHasOthers();
    const wide = useWide();
    const shared = hasOthers && (tab === 'sites' || tab === 'backups') ? tab : null;
    const menu: MenuItem[] = [
        ...(shared && !wide
            ? [
                  {
                      label: `${partLabel(shared)} of all servers`,
                      icon: 'grid' as const,
                      detail: 'With the same search and filters',
                      onSelect: () => openAll(shared),
                  },
              ]
            : []),
        ...(ready && !available
            ? []
            : [
                  {
                      label: 'Copy IP address',
                      icon: 'server' as const,
                      detail: server.ip_address,
                      onSelect: () => copyText(server.ip_address, 'the IP address'),
                  },
                  {
                      label: 'Copy SSH command',
                      icon: 'terminal' as const,
                      detail: ssh,
                      onSelect: () => copyText(ssh, 'the SSH command'),
                  },
              ]),
        ...(tab === 'sites' && available && canManage
            ? [
                  {
                      label: 'Create a status page',
                      icon: 'health' as const,
                      detail: 'For the people who use these sites',
                      onSelect: () => router.visit(`/status-pages/create?server=${server.id}`),
                  },
              ]
            : []),
        ...(available && canManage && !hasSecondProgram(server.programs)
            ? [
                  {
                      label: 'Add MySQL…',
                      icon: 'database' as const,
                      detail: 'Beside what this server has',
                      onSelect: () =>
                          tab === 'databases' ? askForProgram() : router.visit(addProgramHref(server.id, 'mysql')),
                  },
              ]
            : []),
        ...(available && canManage
            ? [
                  {
                      label: 'Get the restart command…',
                      icon: 'restart' as const,
                      detail: sites.length > 0 ? `${plural(sites.length, 'site')} down for about 40\u00a0s` : undefined,
                      onSelect: () => setFix('restart'),
                  },
              ]
            : []),
        ...(canRetrust
            ? [
                  {
                      label: 'Re-trust host key…',
                      icon: 'ssh-key' as const,
                      detail: 'Only after a rebuild; goes to the host key',
                      danger: true,
                      onSelect: () =>
                          tab && tab !== 'access'
                              ? router.visit(tabHref(server.id, 'access'), {
                                    onSuccess: () => window.requestAnimationFrame(focusRetrust),
                                })
                              : focusRetrust(),
                  },
              ]
            : []),
    ];

    const meta = [
        server.ssh_port && server.ssh_port !== 22 ? `port ${server.ssh_port}` : null,
        // A server that is ready has the rest beside its charts.
        ...(ready ? [] : [formatServerSize(server.size_label), ...programNames(server.programs)]),
    ]
        .filter(Boolean)
        .join(' · ');
    const provider = providerName(server.provider);
    const look: StatusLook = waiting
        ? { label: 'Waiting for its key', tone: 'neutral', icon: 'ssh-key' }
        : ready
          ? answer.look
          : lookFor(serverStatus, server.status);
    const listed = tab === 'sites' || tab === 'databases' || tab === 'backups';
    const add =
        !available || !canManage
            ? null
            : tab === 'databases'
              ? { label: 'Add a database', icon: 'database' as const, href: newDatabaseHref(server) }
              : sites.length > 0 && (tab === 'overview' || tab === 'sites')
                ? { label: 'Add a site', icon: 'site' as const, href: `/sites/create?server=${server.id}` }
                : null;
    // One solid button on a page: the answer has it before the header.
    const headerLeads = tab === 'sites' || tab === 'databases' || (tab === 'overview' && answer.trouble === null);

    return (
        <>
            <PageHeader
                icon="server"
                crumbs={[
                    { label: 'Servers', href: '/servers' },
                    { label: server.name, switcher },
                ]}
                title={<span className="font-mono tracking-[-0.02em]">{server.name}</span>}
                part={tab ? partLabel(tab) : undefined}
                badge={<StateLabel size="sm" look={look} />}
                pages={tab && <PartPicker name={server.name} tab={tab} parts={serverParts(page)} state={[look]} />}
                description={
                    (tab === null || tab === 'overview') && (
                        <span
                            id="server-facts"
                            className={cn(
                                'flex flex-wrap items-center gap-x-3 gap-y-1 text-ui text-fg-muted',
                                tab && !facts && 'max-sm:[&_[data-more]]:hidden',
                            )}
                        >
                            {/* On wide screens it stands in the menu of the server. */}
                            <ServerAddress
                                ip={server.ip_address}
                                className={cn('text-[12px] text-fg-2', tab && 'lg:hidden')}
                            />
                            {server.second_ip_address && (
                                <span data-more="" className="flex max-w-full min-w-0 flex-wrap items-center gap-x-1.5">
                                    <ServerAddress ip={server.second_ip_address} className="text-[12px] text-fg-2" />
                                    {/* A database server keeps the ports closed that the panel tries. */}
                                    {server.second_ip_answers === false && server.role !== 'database' && (
                                        <span title="Sokmo tried ports 443 and 80. It tries again once a day.">
                                            no answer from outside
                                        </span>
                                    )}
                                </span>
                            )}
                            {meta && <span className="nums [overflow-wrap:anywhere]">{meta}</span>}
                            <span data-more="" className="flex flex-wrap items-center gap-x-3 gap-y-1">
                                <RoleChip role={server.role} />
                                {!ready && provider && (
                                    <span className="inline-flex items-center gap-1.5">
                                        <ProviderChip provider={server.provider} />
                                    </span>
                                )}
                                {!ready && server.created_at && (
                                    <Time at={server.created_at} mode="date" prefix="added " focusable />
                                )}
                                {ready && inProject && (
                                    <Link
                                        href={`/projects/${inProject.id}`}
                                        className="tap-compact hover:text-fg hover:underline [overflow-wrap:anywhere]"
                                    >
                                        Project · {inProject.name}
                                    </Link>
                                )}
                            </span>
                            {tab && (
                                <DetailsToggle open={facts} controls="server-facts" onToggle={() => setFacts(!facts)} />
                            )}
                        </span>
                    )
                }
                menu={
                    (menu.length > 0 || add) && (
                        <>
                            {add && (
                                <Link
                                    href={add.href}
                                    aria-label={add.label}
                                    title={add.label}
                                    className={cn(
                                        'ui-press grid h-8 w-8 place-items-center rounded-md border lg:hidden pointer-coarse:h-9 pointer-coarse:w-9',
                                        headerLeads
                                            ? 'border-transparent bg-accent text-fg-on-accent'
                                            : 'border-line-strong/70 bg-subtle text-fg light:bg-panel',
                                    )}
                                >
                                    <Plus size={16} />
                                </Link>
                            )}
                            {menu.length > 0 && (
                                <Menu size="md" label={`More actions for ${server.name}`} items={menu} />
                            )}
                        </>
                    )
                }
                actions={
                    ready ? (
                        (shared || add) && (
                            <>
                                {shared && <ServerScope list={shared} />}
                                {add && (
                                    <Button
                                        href={add.href}
                                        icon={add.icon}
                                        variant={headerLeads ? 'primary' : 'default'}
                                    >
                                        {add.label}
                                    </Button>
                                )}
                            </>
                        )
                    ) : (
                        <>
                            {project}
                            {canManage && waiting && <EditServer server={server} />}
                        </>
                    )
                }
                // There the button is a plus beside the name, so the pages come right after it.
                actionsClassName={listed || (ready && tab === 'overview') ? 'max-lg:hidden' : 'max-sm:justify-end!'}
            />

            {pinned && server.status === 'provisioning' && <NextStep after="server" id={server.id} />}

            {!pinned && !failed && <HostKeyCard server={server} mismatch={false} />}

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
                                            variant={hostKeyMismatch || !pinned ? 'default' : 'primary'}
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
                                    {!pinned && (
                                        <p className="self-end text-[12.5px] text-fg-muted">
                                            To retry,{' '}
                                            <a href="#host-key" className="tap-compact text-accent-fg hover:underline">
                                                verify the host key
                                            </a>{' '}
                                            first.
                                        </p>
                                    )}
                                </>
                            ) : (
                                <ReadOnlyNote>Only owners and admins can retry provisioning.</ReadOnlyNote>
                            )}
                        </div>
                    )}
                </Card>
            )}

            {ready && (tab === null || tab === 'overview') && (
                <Overview key={server.id} page={page} answer={answer} onFix={setFix} />
            )}
            {tab === 'sites' && sites.length > 0 && (
                <SitesList key={server.id} server={server} sites={sites as SiteRow[]} />
            )}
            {tab === 'sites' && sites.length === 0 && <NoSites server={server} manage={canManage} />}
            {tab === 'databases' && <ServerDatabases key={server.id} page={page} />}
            {tab === 'backups' && page.backups && <ServerBackups key={server.id} backups={page.backups} />}
            {ready && (tab === null || tab === 'access') && <Access key={`access-${server.id}`} page={page} />}
            {ready && (tab === null || tab === 'updates') && (
                <Updates key={`updates-${server.id}`} page={page} onFix={canManage ? setFix : undefined} />
            )}
            {tab === 'logs' && page.logs && <ServerLogs key={`logs-${server.id}`} page={page} logs={page.logs} />}
            {ready && (tab === null || tab === 'settings') && (
                <Settings key={`settings-${server.id}`} page={page} setup={steps.length > 0 ? items : []} />
            )}
            {!ready && (
                <>
                    {sites.length > 0 && <ServerSites server={server} sites={sites} />}
                    {(pinned || failed) && <HostKeyCard server={server} mismatch={hostKeyMismatch} />}
                    {canManage && <RemoveServer server={server} sites={sites} databases={databases.length} />}
                </>
            )}

            {ready && (
                <FixDialog kind={fix} onClose={() => setFix(null)} server={server.name} ssh={ssh} sites={sites} />
            )}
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
                    {formatList(
                        [
                            ...programNames(server.programs),
                            server.web_server && partName(server.web_server),
                            'the Sokmo agent',
                        ].filter((name) => typeof name === 'string'),
                    )}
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
                {/* A failed check may ask for another choice here. */}
                <details className="group border-t border-line" open={state.failures.length > 0}>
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
