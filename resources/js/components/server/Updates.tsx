import { Link, router, usePage } from '@inertiajs/react';
import { useState } from 'react';

import { ConfirmButton, RestartPostgresButton } from '@/components/Actions';
import { Badge } from '@/components/Badge';
import { Card, CardHeader } from '@/components/Card';
import { Banner, FormAlert } from '@/components/FormAlert';
import { RuntimeChip } from '@/components/icons/Chips';
import { OldFilesSummary, RestartOldFiles, UpdatesSummary } from '@/components/ServerUpdates';
import { StatusChip } from '@/components/SettingsNav';
import { StatusMark } from '@/components/StatusLed';
import { Time } from '@/components/Time';
import { visitToast } from '@/components/Toast';
import { Unknown } from '@/components/Unknown';
import { useLivePoll } from '@/hooks/useLivePoll';
import { formatDuration, plural } from '@/lib/format';
import type { ServerDetail, SiteUnit } from '@/types/models';
import type { ServerShowPageProps } from '@/types/pages';

import { InfoRow } from './bits';
import { FixButton, type FixKind } from './FixDialog';
import { isStale } from './Health';
import { tabHref } from '@/lib/serverParts';

/** What waits, what a restart is needed for, and what restarts by itself. */
export function Updates({
    page,
    onFix,
}: {
    page: ServerShowPageProps;
    /** Opens the command for a fix. Missing when the viewer can't act on the server. */
    onFix?: (kind: FixKind) => void;
}) {
    const { server, sites, updates: waiting, can_manage: manage } = page;
    const m = page.snapshot ?? page.metrics?.latest;
    const siteCount = sites.length;
    const packages = m?.reboot_required_packages ?? [];
    // All on one page, the overview has said it.
    const errors = page.snapshot?.errors ?? [];
    const { security_updates_pending: security, updates_pending: updates, services_need_restart: restarts } = m ?? {};
    useLivePoll(page.tab === 'updates' && !server.switching_agent, 60_000, ['snapshot', 'updates'], 'pause');
    const stale = m ? isStale(m.captured_at) : false;
    return (
        <>
            <Card as="section" aria-labelledby="system-title">
                <CardHeader
                    id="system-title"
                    title="Updates and restarts"
                    icon="system"
                    description={
                        m &&
                        (stale || !waiting) && (
                            <Time
                                at={m.captured_at}
                                prefix={stale ? 'last looked ' : 'looked '}
                                className={stale ? 'font-medium text-attention-fg' : undefined}
                            />
                        )
                    }
                />
                <dl className="flex flex-col divide-y divide-line-muted border-t border-line">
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
                    <InfoRow
                        label="Reboot"
                        action={
                            m?.reboot_required && onFix ? (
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
                        {typeof m?.reboot_required !== 'boolean' ? (
                            <Unknown label="Not measured" />
                        ) : m?.reboot_required ? (
                            <span className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
                                <Badge tone="warn">
                                    <StatusMark tone="warn" pulse={false} />
                                    Reboot needed
                                </Badge>
                                {typeof m?.uptime_seconds === 'number' && (
                                    <span className="text-[12px] text-fg-muted">
                                        running for {formatDuration(m.uptime_seconds * 1000)}
                                    </span>
                                )}
                                {packages.length > 0 && (
                                    <span className="font-mono text-[11.5px] text-fg-muted [overflow-wrap:anywhere]">
                                        for {packages.slice(0, 3).join(', ')}
                                        {packages.length > 3 ? ` and ${packages.length - 3} more` : ''}
                                    </span>
                                )}
                            </span>
                        ) : (
                            <span className="text-fg-muted">
                                Not needed
                                {typeof m?.uptime_seconds === 'number' &&
                                    ` · running for ${formatDuration(m.uptime_seconds * 1000)}`}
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
                    {m?.kernel_running && (
                        <InfoRow label="Kernel">
                            <span className="font-mono text-[12px] text-fg-2 [overflow-wrap:anywhere]">
                                {m.kernel_running}
                            </span>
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

            <Maintenance
                server={server}
                canManage={manage}
                sites={sites}
                postgresOld={waiting?.old_files.some((row) => row.kind === 'postgresql')}
            />
        </>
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
            <CardHeader icon="settings" title="Automatic restarts" />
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
                            {enrolled ? (
                                server.reboot_window ? (
                                    'At 03:30 server time when security updates require a restart.'
                                ) : (
                                    'Restart the server yourself after updates that need it, or let Ubuntu do it at 03:30 server time.'
                                )
                            ) : (
                                <>
                                    Available after{' '}
                                    <Link
                                        href={tabHref(server.id, 'access')}
                                        className="tap-compact text-accent-fg hover:underline"
                                    >
                                        switching to the Sokmo agent
                                    </Link>
                                    .
                                </>
                            )}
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
                {!canManage && (
                    <p className="py-3 text-[12.5px] text-fg-muted">Only owners and admins can change these.</p>
                )}
                <FormAlert title="Couldn’t apply the change" messages={[toasted ? null : errors?.operation]} />
            </div>
        </Card>
    );
}
