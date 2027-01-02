import { Link, router, usePage } from '@inertiajs/react';
import { useState } from 'react';

import { ConfirmButton } from '@/components/Actions';
import { Badge } from '@/components/Badge';
import { Card, CardHeader } from '@/components/Card';
import { Banner, FormAlert } from '@/components/FormAlert';
import { OlderAgent } from '@/components/ServerUpdates';
import { StatusPill } from '@/components/Badge';
import { StatusMark } from '@/components/StatusLed';
import { Time } from '@/components/Time';
import { visitToast } from '@/components/Toast';
import { Unknown } from '@/components/Unknown';
import { useLivePoll } from '@/hooks/useLivePoll';
import { plural } from '@/lib/format';
import { tabHref } from '@/lib/serverParts';
import { isStale } from '@/lib/serverState';
import type { ServerDetail } from '@/types/models';
import type { ServerShowPageProps } from '@/types/pages';

import { InfoRow } from './bits';
import { FixButton, siteNames, type FixKind } from './FixDialog';
import { Installed } from './Installed';
import { RestartRow } from './RestartRow';
import { ServerComposer } from './ServerComposer';
import { UpdatesRow } from './UpdatesRow';

/** What waits, what a restart is needed for, and what restarts by itself. */
export function Updates({
    page,
    onFix,
}: {
    page: ServerShowPageProps;
    /** Opens the command for a fix. Missing when the viewer can't act on the server. */
    onFix?: (kind: FixKind) => void;
}) {
    const { server, updates: waiting, can_manage: manage } = page;
    const m = page.snapshot ?? page.metrics?.latest;
    const silent = Boolean(server.unreachable_since);
    // All on one page, the overview has said it.
    const errors = page.snapshot?.errors ?? [];
    const { security_updates_pending: security, updates_pending: updates } = m ?? {};
    useLivePoll(
        page.tab === 'updates' && !server.switching_agent,
        60_000,
        ['snapshot', 'reading', 'updates', 'installs', 'composer'],
        'pause',
    );
    const stale = m ? isStale(m.captured_at) : false;
    // A source that cannot be read says its own date below.
    const looked =
        waiting?.reason !== 'no_answer' &&
        ((!stale && waiting?.state !== 'unknown' && waiting?.looked_at) || m?.captured_at);
    const errorBag = usePage().props.errors as Record<string, string | undefined> | undefined;
    const [busy, setBusy] = useState(false);
    /** The last change reports in its toast, so its error is not repeated here. */
    const [toasted, setToasted] = useState(false);
    const enrolled = !silent && server.ssh_user === 'sokmo' && !server.public_key && !server.switching_agent;
    function apply(operation: 'enable_reboots' | 'restart_postgres' | 'restart_database') {
        setToasted(false);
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
        <>
            <Card as="section" aria-labelledby="system-title">
                <CardHeader
                    id="system-title"
                    title="Updates and restarts"
                    icon="system"
                    description={
                        looked && (
                            <Time
                                at={looked}
                                prefix={stale ? 'last looked ' : 'looked '}
                                className={stale ? 'font-medium text-attention-fg' : undefined}
                            />
                        )
                    }
                />
                <dl className="flex flex-col divide-y divide-line-muted border-t border-line">
                    {waiting && waiting.reason !== 'agent' ? (
                        <UpdatesRow updates={waiting} onFix={silent ? undefined : onFix} />
                    ) : (
                        <InfoRow
                            label="Updates"
                            tall
                            action={
                                onFix && !silent && updates ? (
                                    <FixButton onClick={() => onFix('updates')}>Get the install command</FixButton>
                                ) : undefined
                            }
                        >
                            {waiting ? (
                                <OlderAgent
                                    security={security}
                                    agent={
                                        server.ssh_user === 'sokmo' ? (
                                            'Sokmo updates the agent on this server by itself, and then sees all of them.'
                                        ) : (
                                            <>
                                                <Link
                                                    href={tabHref(server.id, 'access')}
                                                    className="tap-compact text-accent-fg hover:underline"
                                                >
                                                    Switch to the Sokmo agent
                                                </Link>{' '}
                                                to see all of them.
                                            </>
                                        )
                                    }
                                />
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
                                        <span className="nums text-[12px] text-fg-muted">
                                            {plural(updates - (security ?? 0), security ? 'other update' : 'update')}
                                        </span>
                                    )}
                                </span>
                            )}
                        </InfoRow>
                    )}
                    <RestartRow
                        page={page}
                        snapshot={m}
                        onFix={onFix}
                        database={
                            manage && enrolled
                                ? {
                                      busy,
                                      restart: (kind) =>
                                          apply(kind === 'postgresql' ? 'restart_postgres' : 'restart_database'),
                                  }
                                : undefined
                        }
                    />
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

            {page.composer && (
                <ServerComposer server={server} composer={page.composer} canManage={manage} silent={silent} />
            )}

            {page.installs && <Installed server={server} installs={page.installs} />}

            <FormAlert title="Couldn’t apply the change" messages={[toasted ? null : errorBag?.operation]} />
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
                    <NightRestart
                        page={page}
                        canChange={manage && enrolled}
                        enrolled={enrolled}
                        busy={busy}
                        turnOn={() => apply('enable_reboots')}
                        turnOff={() => {
                            setToasted(true);
                            setReboots(server, false, setBusy);
                        }}
                    />
                    {!manage && (
                        <p className="py-3 text-[12.5px] text-fg-muted">Only owners and admins can change this.</p>
                    )}
                </div>
            </Card>
        </>
    );
}

/** Turning restarts off is harmless and easy to reverse, so it happens at once and offers Undo. */
function setReboots(server: ServerDetail, on: boolean, onBusy: (busy: boolean) => void, toast?: number) {
    const word = on ? 'on' : 'off';
    const report = visitToast({
        id: toast,
        loading: `Turning automatic restarts ${word}…`,
        failed: `Couldn’t turn automatic restarts ${word}. Try again.`,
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

function NightRestart({
    page,
    canChange,
    enrolled,
    busy,
    turnOn,
    turnOff,
}: {
    page: ServerShowPageProps;
    canChange: boolean;
    enrolled: boolean;
    busy: boolean;
    turnOn: () => void;
    turnOff: () => void;
}) {
    const { server, sites, reading, updates } = page;
    const on = server.reboot_window;
    const planned = updates?.reboot_at;
    return (
        <div className="flex flex-wrap items-center gap-x-3 gap-y-2 py-3">
            <div className="min-w-0 flex-[1_1_180px]">
                <p className="flex flex-wrap items-center gap-2 font-medium">
                    Restart the server at night
                    <StatusPill tone={on ? 'ok' : 'neutral'}>{on ? 'On' : 'Off'}</StatusPill>
                </p>
                <p className="mt-1 max-w-[68ch] text-xs text-pretty text-fg-muted">
                    {server.unreachable_since ? (
                        'You can change this once the server answers again.'
                    ) : !enrolled ? (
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
                    ) : (
                        <>
                            {on
                                ? 'At 03:30 server time, only when an update needs it.'
                                : 'Off: you restart the server after updates that need it. Turned on, Ubuntu does it at 03:30 server time.'}
                            {planned && (
                                <>
                                    {' '}
                                    A restart is planned for <Time at={planned} mode="datetime" focusable />.
                                </>
                            )}
                            {on &&
                                planned === null &&
                                reading?.reboot_required &&
                                ' None is planned yet. Ubuntu plans it after the next daily update.'}
                        </>
                    )}
                </p>
            </div>
            {canChange && (
                <ConfirmButton
                    immediate={on}
                    question={`Turn on automatic restarts for ${server.name}?`}
                    description={
                        <>
                            Ubuntu may restart the server at 03:30 server time after a kernel or security update.
                            {sites.length > 0 && (
                                <p className="mt-2 max-w-[68ch] [overflow-wrap:anywhere]">
                                    Down for about 40 seconds: {siteNames(sites)}.
                                </p>
                            )}
                        </>
                    }
                    confirmLabel="Turn on"
                    busy={busy}
                    onConfirm={on ? turnOff : turnOn}
                    srLabel="automatic restarts"
                >
                    {on ? 'Turn off' : 'Turn on'}
                </ConfirmButton>
            )}
        </div>
    );
}
