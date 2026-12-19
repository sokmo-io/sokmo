import { router, usePage } from '@inertiajs/react';
import { useState } from 'react';

import { ChevronRight, RotateCcw, ShieldAlert, Package, RefreshCw } from 'lucide-react';
import type { ReactNode } from 'react';

import { ConfirmButton, CopyButton } from '@/components/Actions';
import { Badge, StateLabel } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { EmptyState } from '@/components/EmptyState';
import { Banner, FormAlert } from '@/components/FormAlert';
import { formatBytes, formatUptime, Gauge, meterTone, Sparkline } from '@/components/Meters';
import { PageHeader, SectionTitle } from '@/components/PageHeader';
import { PawChecklist, PawSteps, type ChecklistItem } from '@/components/PawSteps';
import { RackUnit } from '@/components/ServerRack';
import { useLivePoll } from '@/hooks/useLivePoll';
import { formatDateTime, plural, timeAgo } from '@/lib/format';
import { FINGERPRINT_COMMAND, isHostKeyMismatch } from '@/lib/hostKey';
import { lookFor, provisionLabels, serverStatus } from '@/lib/oyen';
import type { MetricsPoint, ProvisionStep, ServerDetail, ServerMetrics } from '@/types/models';
import type { ServerShowPageProps } from '@/types/pages';

function checklist(steps: ProvisionStep[], waiting: boolean): ChecklistItem[] {
    if (steps.length === 0) {
        return provisionLabels.map((label, index) => ({ key: index, label, state: 'pending' }));
    }
    return [...steps]
        .sort((a, b) => a.position - b.position)
        .map((step) => ({
            key: step.position,
            label: step.label,
            // Before the first run nothing is running yet, whatever the placeholder rows say.
            state: waiting && step.status === 'running' ? 'pending' : step.status,
            duration_ms: step.duration_ms,
            output: step.output,
        }));
}

/** A one-liner to paste in a root shell on the new server. */
function authorizeCommand(key: string): string {
    const quoted = `'${key.trim().replace(/'/g, `'\\''`)}'`;
    return `mkdir -p /root/.ssh && echo ${quoted} >> /root/.ssh/authorized_keys && chmod 700 /root/.ssh && chmod 600 /root/.ssh/authorized_keys`;
}

export default function ServersShow({
    server,
    steps,
    sites,
    metrics,
    panel_ip_missing,
    can_manage,
}: ServerShowPageProps) {
    const pageErrors = usePage().props.errors as Record<string, string | undefined> | undefined;
    const [starting, setStarting] = useState(false);
    /** Set once a start was accepted: the job may not have written its first step yet. */
    const [requested, setRequested] = useState(false);
    const [startError, setStartError] = useState<string | null>(null);
    // Owners and admins start, retry and re-trust; a missing flag means the backend allows it.
    const canManage = can_manage !== false;

    const failed = server.status === 'failed';
    const hostKeyMismatch = failed && isHostKeyMismatch(server.provision_error);
    const started = Boolean(server.provision_started) || requested;
    // A new server sits in "provisioning" until someone presses Start; only a started one is building.
    const waiting = server.status === 'provisioning' && !started;
    const provisioning = server.status === 'provisioning' && started;
    const items = checklist(steps, waiting);
    const done = items.filter((item) => item.state === 'ok' || item.state === 'skipped').length;

    useLivePoll(provisioning, 3000, ['server', 'steps', 'sites']);

    function provision() {
        router.post(
            `/servers/${server.id}/provision`,
            {},
            {
                preserveScroll: true,
                onStart: () => {
                    setStarting(true);
                    setStartError(null);
                },
                onSuccess: () => setRequested(true),
                onError: (errors) =>
                    setStartError(Object.values(errors)[0] ?? 'Oyen couldn’t start provisioning. Try again.'),
                onFinish: () => setStarting(false),
            },
        );
    }

    const startMessages = [startError, pageErrors?.server];

    const meta = [
        server.ip_address,
        server.ssh_port && server.ssh_port !== 22 ? `port ${server.ssh_port}` : null,
        server.size_label,
        server.provider === 'digitalocean' ? 'DigitalOcean' : server.provider === 'custom' ? 'own server' : null,
    ]
        .filter(Boolean)
        .join(' · ');

    return (
        <>
            <PageHeader
                icon="server"
                crumbs={[{ label: 'Servers', href: '/servers' }, { label: server.name }]}
                title={server.name}
                badge={
                    <StateLabel
                        size="sm"
                        look={
                            waiting
                                ? { label: 'Waiting for its key', tone: 'neutral', icon: 'ssh-key' }
                                : lookFor(serverStatus, server.status)
                        }
                    />
                }
                description={
                    <span className="flex flex-wrap items-center gap-x-3 gap-y-1">
                        <span className="font-mono text-[13px] text-fg [overflow-wrap:anywhere]">{meta}</span>
                        {server.created_at && <span>Added {formatDateTime(server.created_at)}</span>}
                    </span>
                }
                actions={
                    server.status === 'ready' && (
                        <Button href={`/sites/create?server=${server.id}`} icon="site">
                            Add a site
                        </Button>
                    )
                }
            />

            {waiting && (
                <Card as="section" aria-labelledby="access-title">
                    <CardHeader
                        id="access-title"
                        title="Let Oyen in, then press Start"
                        description="Two steps, then Oyen sets the server up on his own."
                    />
                    <ol className="flex list-none flex-col divide-y divide-line-muted">
                        <li className="flex gap-3 px-4 py-4">
                            <StepNumber n={1} />
                            <div className="flex min-w-0 flex-auto flex-col gap-2.5">
                                <p className="text-sm leading-relaxed">
                                    Add Oyen&apos;s key to <strong className="font-semibold">root</strong>&apos;s{' '}
                                    <InlineCode>~/.ssh/authorized_keys</InlineCode> on{' '}
                                    <InlineCode>{server.ip_address}</InlineCode>. On DigitalOcean you can also paste it
                                    as an SSH key when you create the droplet.
                                </p>
                                {server.public_key ? (
                                    <>
                                        <PublicKey value={server.public_key} />
                                        <p className="text-[13px] text-fg-muted">
                                            Already on the server as root? This adds the key and nothing else:
                                        </p>
                                        <CommandBox value={authorizeCommand(server.public_key)} label="Copy command" />
                                    </>
                                ) : (
                                    <Banner tone="danger">
                                        This server has no key yet. Reload the page; if it stays empty, add the server
                                        again.
                                    </Banner>
                                )}
                            </div>
                        </li>
                        <li className="flex gap-3 px-4 py-4">
                            <StepNumber n={2} />
                            <div className="flex min-w-0 flex-auto flex-col items-start gap-3">
                                <p className="text-sm leading-relaxed">
                                    Press Start. Oyen connects over SSH
                                    {server.ssh_port && server.ssh_port !== 22 ? ` on port ${server.ssh_port}` : ''} and
                                    works through the seven steps below.
                                </p>
                                {canManage ? (
                                    <>
                                        <FormAlert title="Oyen couldn’t start" messages={startMessages} />
                                        <Button
                                            icon="deploy"
                                            onClick={provision}
                                            loading={starting}
                                            loadingText="Starting…"
                                        >
                                            Start provisioning
                                        </Button>
                                    </>
                                ) : (
                                    <ReadOnlyNote>Only owners and admins can start provisioning.</ReadOnlyNote>
                                )}
                            </div>
                        </li>
                    </ol>
                    <details className="group border-t border-line-muted">
                        <Summary>What Oyen will do</Summary>
                        <PawChecklist items={items} className="border-t border-line-muted" />
                    </details>
                </Card>
            )}

            {(provisioning || failed) && (
                <Card as="section" aria-labelledby="setup-title" className={failed ? 'border-danger-line' : undefined}>
                    <CardHeader
                        id="setup-title"
                        title={
                            hostKeyMismatch
                                ? 'Oyen stopped: this server’s identity changed'
                                : failed
                                  ? 'Setup hit a wall'
                                  : 'Setting up the server'
                        }
                        description={
                            hostKeyMismatch
                                ? 'The server answered with a different SSH host key than the one Sokmo trusted, so Oyen didn’t send it anything. Read “SSH host key” below before you retry.'
                                : failed
                                  ? 'One step failed, so Oyen stopped there. Fix what it needs on the server, then retry: Oyen picks up at the step that failed.'
                                  : 'This takes a few minutes. You can leave this page; Oyen keeps going and writes it all in the diary.'
                        }
                        actions={
                            <span className="nums text-xs text-fg-muted">
                                {done} of {items.length} steps
                            </span>
                        }
                    />
                    <div className="flex flex-col gap-3 px-4 pt-4">
                        <PawSteps total={items.length} done={done} failed={failed} />
                        {failed && server.provision_error && (
                            <pre className="rounded-md border border-danger-line bg-danger-muted px-3 py-2.5 font-mono text-xs leading-relaxed whitespace-pre-wrap text-danger-fg [overflow-wrap:anywhere]">
                                {server.provision_error}
                            </pre>
                        )}
                    </div>
                    <div aria-live="polite" className="mt-4 border-t border-line-muted">
                        <PawChecklist items={items} />
                    </div>
                    {failed && !hostKeyMismatch && server.public_key && (
                        <details className="group border-t border-line-muted">
                            <Summary>Couldn’t connect? Check Oyen’s key is on the server</Summary>
                            <div className="flex flex-col gap-2 px-4 pb-4">
                                <PublicKey value={server.public_key} />
                                <CommandBox value={authorizeCommand(server.public_key)} label="Copy command" />
                            </div>
                        </details>
                    )}
                    {failed && (
                        <div className="flex flex-col items-start gap-3 rounded-b-md border-t border-line-muted bg-subtle px-4 py-3">
                            {canManage ? (
                                <>
                                    <FormAlert title="Oyen couldn’t retry" messages={startMessages} />
                                    <div className="flex flex-wrap gap-2">
                                        {hostKeyMismatch && (
                                            <Button href="#host-key" icon="firewall">
                                                Check the host key
                                            </Button>
                                        )}
                                        <Button
                                            icon="rollback"
                                            variant={hostKeyMismatch ? 'default' : 'primary'}
                                            onClick={provision}
                                            loading={starting}
                                            loadingText="Retrying…"
                                        >
                                            Retry provisioning
                                        </Button>
                                    </div>
                                </>
                            ) : (
                                <ReadOnlyNote>Only owners and admins can retry provisioning.</ReadOnlyNote>
                            )}
                        </div>
                    )}
                </Card>
            )}

            {panel_ip_missing && server.status !== 'provisioning' && (
                <section aria-labelledby="panel-ip-title">
                    <Banner tone="warning" title={<span id="panel-ip-title">fail2ban may lock the panel out</span>}>
                        Sokmo doesn’t know its own public IP, so the server’s fail2ban can’t allow-list it. A few failed
                        SSH logins from the panel and the server bans it, and deploys stop. Set{' '}
                        <InlineCode>SOKMO_PANEL_IP</InlineCode> in the panel’s <InlineCode>.env</InlineCode> to its
                        public address (several are fine, comma-separated), then restart the panel.
                    </Banner>
                </section>
            )}

            {server.status === 'ready' && <Health metrics={metrics} />}

            {(server.provision_started || server.host_key_fingerprint || hostKeyMismatch) && (
                <HostKeyCard server={server} mismatch={hostKeyMismatch} canManage={canManage} />
            )}

            <section aria-labelledby="sites-title" className="flex flex-col gap-3">
                <SectionTitle id="sites-title" aside={sites.length > 0 ? plural(sites.length, 'site') : undefined}>
                    Sites on this server
                </SectionTitle>
                {sites.length > 0 ? (
                    <Card>
                        <ul className="flex flex-col divide-y divide-line-muted" aria-label={`Sites on ${server.name}`}>
                            {sites.map((site) => (
                                <RackUnit key={site.id} site={site} />
                            ))}
                        </ul>
                    </Card>
                ) : (
                    <EmptyState
                        scene="empty-sites"
                        title="No sites on this server"
                        level="h3"
                        action={
                            server.status === 'ready' ? (
                                <Button href={`/sites/create?server=${server.id}`} icon="site">
                                    Create a site
                                </Button>
                            ) : undefined
                        }
                    >
                        {server.status === 'ready'
                            ? 'Point a domain and a GitHub repo at it. Rust or Go, Oyen knows how each one deploys.'
                            : 'Once Oyen finishes setting up, you can point a domain and a GitHub repo at it.'}
                    </EmptyState>
                )}
            </section>

            {server.status === 'ready' && steps.length > 0 && (
                <Card as="section" aria-label="How Oyen set it up">
                    <details className="group">
                        <Summary>How Oyen set it up</Summary>
                        <PawChecklist items={items} className="border-t border-line-muted" />
                    </details>
                </Card>
            )}
        </>
    );
}

function series(points: MetricsPoint[], key: keyof Omit<MetricsPoint, 'captured_at'>) {
    return points.map((point) => point[key]);
}

function pct(value: number | null | undefined): string {
    return value === null || value === undefined ? '?' : `${Math.round(value)}%`;
}

/** What Oyen last measured on the server, with 24-hour lines. */
function Health({ metrics }: { metrics?: ServerMetrics | null }) {
    if (!metrics) {
        return (
            <section aria-labelledby="health-title" className="flex flex-col gap-3">
                <SectionTitle id="health-title">Health</SectionTitle>
                <EmptyState scene="deploying" title="Not measured yet" level="h3">
                    Oyen checks CPU, memory, disk and pending updates every few minutes. The first numbers show here
                    shortly after the server is ready.
                </EmptyState>
            </section>
        );
    }
    const m = metrics.latest;
    const points = metrics.series;
    const disk = m.root_used_percent ?? m.disk_used_percent;
    const loads = [m.load_1m, m.load_5m, m.load_15m].map((load) =>
        load === null || load === undefined ? '?' : load.toFixed(2),
    );
    const noSwap = m.swap_total_bytes === 0;
    const security = m.security_updates_pending ?? 0;
    const updates = m.updates_pending ?? 0;
    const restarts = m.services_need_restart ?? 0;
    const packages = m.reboot_required_packages ?? [];
    const errors = m.errors ?? [];

    return (
        <section aria-labelledby="health-title" className="flex flex-col gap-3">
            <SectionTitle
                id="health-title"
                aside={
                    <time dateTime={m.captured_at} title={formatDateTime(m.captured_at)}>
                        Measured {timeAgo(m.captured_at)}
                    </time>
                }
            >
                Health
            </SectionTitle>

            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 xl:grid-cols-4">
                <Gauge
                    label="CPU"
                    percent={m.cpu_percent}
                    detail={`Load ${loads.join(' · ')}${m.cpus ? ` on ${plural(m.cpus, 'CPU')}` : ''}`}
                >
                    <Sparkline
                        values={series(points, 'cpu_percent')}
                        max={100}
                        tone={meterTone(m.cpu_percent)}
                        label="CPU over the last 24 hours"
                    />
                </Gauge>
                <Gauge
                    label="Memory"
                    percent={m.mem_used_percent}
                    detail={`${formatBytes(m.mem_used_bytes)} of ${formatBytes(m.mem_total_bytes)} used · ${formatBytes(m.mem_available_bytes)} free`}
                >
                    <Sparkline
                        values={series(points, 'mem_used_percent')}
                        max={100}
                        tone={meterTone(m.mem_used_percent)}
                        label="Memory over the last 24 hours"
                    />
                </Gauge>
                <Gauge
                    label="Disk"
                    percent={disk}
                    detail={
                        <>
                            {formatBytes(m.root_free_bytes)} free of {formatBytes(m.root_total_bytes)} · inodes{' '}
                            {pct(m.root_inodes_used_percent)}
                            {m.home_same_fs === false && (
                                <>
                                    <br />
                                    /home: {pct(m.home_used_percent)} used, {formatBytes(m.home_free_bytes)} free
                                </>
                            )}
                        </>
                    }
                >
                    <Sparkline
                        values={series(points, 'disk_used_percent')}
                        max={100}
                        tone={meterTone(disk)}
                        label="Disk over the last 24 hours"
                    />
                </Gauge>
                <Gauge
                    label="Swap"
                    percent={noSwap ? null : m.swap_used_percent}
                    empty={noSwap ? 'None' : 'Not measured'}
                    detail={
                        noSwap
                            ? 'This server has no swap.'
                            : `${formatBytes(m.swap_used_bytes)} of ${formatBytes(m.swap_total_bytes)} used`
                    }
                >
                    {!noSwap && (
                        <Sparkline
                            values={series(points, 'swap_used_percent')}
                            max={100}
                            tone={meterTone(m.swap_used_percent)}
                            label="Swap over the last 24 hours"
                        />
                    )}
                </Gauge>
            </div>

            <Card>
                <dl className="divide-y divide-line-muted text-sm">
                    <InfoRow label="Uptime">
                        <span className="nums">{formatUptime(m.uptime_seconds)}</span>
                    </InfoRow>
                    {m.kernel_running && (
                        <InfoRow label="Kernel">
                            <span className="font-mono text-[13px] [overflow-wrap:anywhere]">{m.kernel_running}</span>
                        </InfoRow>
                    )}
                    <InfoRow label="Reboot">
                        {m.reboot_required ? (
                            <span className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
                                <Badge tone="warn">
                                    <RotateCcw size={12} aria-hidden="true" />
                                    Reboot needed
                                </Badge>
                                {packages.length > 0 && (
                                    <span className="font-mono text-xs text-fg-muted [overflow-wrap:anywhere]">
                                        for {packages.slice(0, 3).join(', ')}
                                        {packages.length > 3 ? ` and ${packages.length - 3} more` : ''}
                                    </span>
                                )}
                            </span>
                        ) : (
                            <span className="text-fg-muted">Not needed</span>
                        )}
                    </InfoRow>
                    <InfoRow label="Updates">
                        {updates === 0 ? (
                            <span className="text-fg-muted">No updates waiting</span>
                        ) : (
                            <span className="flex flex-wrap items-center gap-2">
                                {security > 0 && (
                                    <Badge tone="bad">
                                        <ShieldAlert size={12} aria-hidden="true" />
                                        {plural(security, 'security update')} waiting
                                    </Badge>
                                )}
                                {updates > security && (
                                    <Badge>
                                        <Package size={12} aria-hidden="true" />
                                        {plural(updates - security, 'other update')}
                                    </Badge>
                                )}
                            </span>
                        )}
                    </InfoRow>
                    {restarts > 0 && (
                        <InfoRow label="Services">
                            <Badge tone="warn">
                                <RefreshCw size={12} aria-hidden="true" />
                                {plural(restarts, 'service')} to restart
                            </Badge>
                        </InfoRow>
                    )}
                </dl>
            </Card>

            {errors.length > 0 && (
                <Banner title="Oyen couldn’t read everything this time">
                    <ul className="list-disc pl-5 font-mono text-xs [overflow-wrap:anywhere]">
                        {errors.map((error) => (
                            <li key={error}>{error}</li>
                        ))}
                    </ul>
                </Banner>
            )}
        </section>
    );
}

/** A key/value row in a box, as on GitHub's settings pages. */
function InfoRow({ label, children }: { label: string; children: ReactNode }) {
    return (
        <div className="flex flex-col gap-1 px-4 py-2.5 sm:flex-row sm:items-center sm:gap-4">
            <dt className="w-28 shrink-0 text-[13px] text-fg-muted">{label}</dt>
            <dd className="min-w-0 flex-1">{children}</dd>
        </div>
    );
}

/**
 * The SSH host key Sokmo pinned at its first connection. Every later connection must show the
 * same key; re-trusting forgets it, so the next connection pins whatever the server presents.
 */
function HostKeyCard({ server, mismatch, canManage }: { server: ServerDetail; mismatch: boolean; canManage: boolean }) {
    const pageErrors = usePage().props.errors as Record<string, string | undefined> | undefined;
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const fingerprint = server.host_key_fingerprint;

    function retrust() {
        router.delete(`/servers/${server.id}/host-key`, {
            preserveScroll: true,
            onStart: () => {
                setBusy(true);
                setError(null);
            },
            onError: (errors) => setError(Object.values(errors)[0] ?? 'Oyen couldn’t forget the host key.'),
            onFinish: () => setBusy(false),
        });
    }

    return (
        <Card
            as="section"
            id="host-key"
            aria-labelledby="host-key-title"
            className={mismatch ? 'scroll-mt-6 border-danger-line' : 'scroll-mt-6'}
        >
            <CardHeader
                id="host-key-title"
                title="SSH host key"
                actions={
                    fingerprint && !mismatch ? (
                        <span className="text-xs text-fg-muted">
                            {server.host_key_trusted_at
                                ? `Trusted ${formatDateTime(server.host_key_trusted_at)}`
                                : 'Trusted'}
                        </span>
                    ) : undefined
                }
            />
            <div className="flex flex-col gap-4 p-4">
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
                                    If you rebuilt the server, re-trust its key below. If you didn’t, stop and find out
                                    why the key changed.
                                </li>
                                <li>Retry provisioning, or the deploy that failed.</li>
                            </ol>
                        </Banner>
                    </div>
                )}

                {fingerprint ? (
                    <div className="flex flex-col gap-1.5">
                        <span id="fingerprint-label" className="text-sm font-semibold">
                            {mismatch ? 'The key Sokmo trusts' : 'Fingerprint'}
                        </span>
                        <div className="flex flex-wrap items-start gap-2">
                            <code
                                aria-labelledby="fingerprint-label"
                                className="min-w-0 flex-[1_1_260px] rounded-md border border-line bg-inset px-3 py-2 font-mono text-xs leading-relaxed break-all text-fg"
                            >
                                {fingerprint}
                            </code>
                            <CopyButton value={fingerprint} label="Copy" />
                        </div>
                        {!mismatch && (
                            <p className="text-xs text-fg-muted">
                                Sokmo checks this on every connection. If the server ever shows a different key, Oyen
                                stops and connects to nothing.
                            </p>
                        )}
                    </div>
                ) : (
                    <p className="text-sm text-fg-muted">
                        No key pinned yet. Sokmo trusts the key the server presents at the next connection and checks it
                        every time after that.
                    </p>
                )}
            </div>

            {fingerprint && (
                <div className="flex flex-col items-start gap-2.5 rounded-b-md border-t border-line-muted bg-subtle px-4 py-3">
                    {canManage ? (
                        <>
                            <FormAlert title="Oyen couldn’t re-trust it" messages={[error, pageErrors?.server]} />
                            <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
                                <ConfirmButton
                                    icon="firewall"
                                    variant={mismatch ? 'primary' : 'default'}
                                    question="Re-trust this server’s host key?"
                                    description={
                                        <>
                                            <span className="block">
                                                Only do this if you rebuilt the server or changed its host keys on
                                                purpose.
                                            </span>
                                            <span className="mt-2 block">
                                                Sokmo forgets the key it trusts now and accepts whatever key the server
                                                shows at the next connection. If someone is intercepting that
                                                connection, Sokmo would trust them instead, and they would see your
                                                deploys and .env values.
                                            </span>
                                            <span className="mt-2 block">
                                                Check the fingerprint on the server’s console first:{' '}
                                                <code className="font-mono text-xs text-fg [overflow-wrap:anywhere]">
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
                                <span className="text-xs text-fg-muted">Owners and admins only.</span>
                            </div>
                        </>
                    ) : (
                        <ReadOnlyNote>Only owners and admins can re-trust a host key.</ReadOnlyNote>
                    )}
                </div>
            )}
        </Card>
    );
}

/** A small numbered circle for a list of instructions. */
function StepNumber({ n }: { n: number }) {
    return (
        <span
            aria-hidden="true"
            className="nums grid size-6 shrink-0 place-items-center rounded-full border border-line bg-subtle text-xs font-semibold text-fg-muted"
        >
            {n}
        </span>
    );
}

/** A disclosure row that reads like a box header, with a turning chevron. */
function Summary({ children }: { children: ReactNode }) {
    return (
        <summary className="focus-inset flex min-h-11 cursor-pointer list-none items-center gap-2 px-4 text-sm font-medium text-fg hover:bg-subtle [&::-webkit-details-marker]:hidden">
            <ChevronRight
                size={16}
                aria-hidden="true"
                className="shrink-0 text-fg-muted transition-transform duration-150 group-open:rotate-90"
            />
            {children}
        </summary>
    );
}

function InlineCode({ children }: { children: ReactNode }) {
    return (
        <code className="rounded-sm bg-hover px-1 py-px font-mono text-[12px] text-fg [overflow-wrap:anywhere]">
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

/** A long single line (a key, a command) that wraps, with a copy button beside it (under it on phones). */
function CommandBox({ value, label }: { value: string; label: string }) {
    return (
        <div className="flex flex-wrap items-start gap-2">
            <code className="min-w-0 flex-[1_1_260px] rounded-md border border-line bg-inset px-3 py-2 font-mono text-xs leading-relaxed break-all text-fg">
                {value}
            </code>
            <CopyButton value={value} label={label} />
        </div>
    );
}

function PublicKey({ value }: { value: string }) {
    return <CommandBox value={value.trim()} label="Copy key" />;
}
