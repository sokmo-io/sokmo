import { HttpResponseError } from '@inertiajs/core';
import { Link, router } from '@inertiajs/react';
import { Fragment, useRef, useState } from 'react';
import { flushSync } from 'react-dom';

import { ActionBar } from '@/components/ActionBar';
import { StateMark } from '@/components/backups/StateMark';
import { SizeBars } from '@/components/backups/SizeBars';
import { StartDialog } from '@/components/backups/StartDialog';
import { BackupWay } from '@/components/backups/Way';
import { Banner } from '@/components/Banner';
import { Button } from '@/components/Button';
import { Card, CardHeader, CardBody } from '@/components/Card';
import { CheckboxCard } from '@/components/Checkbox';
import { CommandBox } from '@/components/CommandBox';
import { Dialog } from '@/components/Dialog';
import { FormAlert } from '@/components/FormAlert';
import { GuideLink } from '@/components/GuideLink';
import { ChevronRight } from '@/components/icons';
import { partName } from '@/components/icons/Chips';
import { FoldedCard } from '@/components/Phone';
import { RestoreStartDialog, useShown } from '@/components/Restore';
import { StepIcon } from '@/components/Steps';
import { Time } from '@/components/Time';
import { notify } from '@/components/Toast';
import { usePermissions } from '@/hooks/usePermissions';
import { useRoomy } from '@/hooks/useWide';
import { byHand, carriesTime, covered, nightWords, olderCopy, readBy, sizesUpTo } from '@/lib/backups';
import { cn } from '@/lib/cn';
import { exactBytes, formatBytes, formatList, formatNumber, plural } from '@/lib/format';
import { panelJson } from '@/lib/panelHttp';
import { stoppedAt } from '@/lib/refusedCopy';
import { backupStatus, lookFor, toneText } from '@/lib/status';
import type {
    Backup,
    BackupDisk,
    BackupKey,
    BackupSummary,
    NightState,
    OldServer,
    StorageOption,
} from '@/types/models';

export const backupActive = (backup: Backup) => backup.status === 'queued' || backup.status === 'running';

/** The panel's own words for a refused request, or `fallback` when it did not answer with any. */
function reason(error: unknown, fallback: string): string {
    if (error instanceof HttpResponseError) {
        try {
            const { message } = JSON.parse(error.response.data) as { message?: unknown };
            if (error.response.status === 422 && typeof message === 'string') return message;
        } catch {
            // Not JSON, such as a proxy's error page.
        }
    }
    return fallback;
}

interface SavedFile {
    name: string;
    content: string;
    /** Goes back to the panel once the file is here, when the panel keeps a note of that. */
    receipt?: string;
}

function saveFile(name: string, content: string) {
    const url = URL.createObjectURL(new Blob([content], { type: 'text/plain' }));
    const link = document.createElement('a');
    link.href = url;
    link.download = name;
    link.click();
    // Some browsers read it only after the click is over.
    window.setTimeout(() => URL.revokeObjectURL(url), 60_000);
}

/**
 * Gets a file with keys and saves it. A file with a receipt counts for the panel only after the report that it is
 * here, because an answer can break off on its way. Then the page reloads what it says about it.
 */
export function FileButton({
    url,
    words,
    missing,
    primary,
    reload,
    className,
}: {
    url: string;
    words: string;
    /** Said when the file did not come and the panel gave no reason. */
    missing: string;
    primary: boolean;
    reload?: string[];
    className?: string;
}) {
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);

    async function download() {
        setBusy(true);
        setError(null);
        try {
            const file = await panelJson<SavedFile>({ method: 'post', url });
            saveFile(file.name, file.content);
            if (file.receipt) {
                await panelJson({ method: 'put', url, data: { receipt: file.receipt } });
                router.reload({ only: reload });
            }
        } catch (error) {
            setError(reason(error, missing));
        } finally {
            setBusy(false);
        }
    }

    return (
        <div className={cn('flex flex-col items-end gap-2', className)}>
            <Button
                size="sm"
                variant={primary ? 'primary' : 'default'}
                loading={busy}
                loadingText="Preparing"
                onClick={download}
                className={className}
            >
                {words}
            </Button>
            <FormAlert messages={[error]} />
        </div>
    );
}

/** Saves the team's key as a file. */
export function KeyButton({ first, primary = first, reload }: { first: boolean; primary?: boolean; reload: string[] }) {
    return (
        <FileButton
            url="/backups/key"
            words={first ? 'Download the key' : 'Download again'}
            missing="Couldn’t get the key. Try again."
            primary={primary}
            reload={reload}
        />
    );
}

export interface KeyProps {
    backupKey: BackupKey | null;
    canDownload: boolean;
    /** The props that change once the key is downloaded. */
    reload: string[];
    /** The recovery file of Sokmo has this key too, and another card on the page offers it. */
    inFile?: boolean;
}

/** The step before the first backup. Shows nothing once the owner has the key. */
export function KeyNotice({ backupKey, canDownload, reload, inFile }: KeyProps) {
    if (backupKey?.downloaded_at || inFile) return null;
    return (
        <Banner
            folded
            tone="warn"
            icon="ssh-key"
            title={canDownload ? 'Save your backup key first.' : 'The owner must save the backup key first.'}
            actions={canDownload && <KeyButton first reload={reload} />}
        >
            Backups are encrypted, and only this key opens them.{' '}
            {canDownload
                ? 'Keep the file outside your servers, such as in a password manager.'
                : 'Ask the owner of this team to open Backups and download it.'}
        </Banner>
    );
}

export function KeyCard({ backupKey, canDownload, reload }: KeyProps) {
    const roomy = useRoomy();
    if (!backupKey?.downloaded_at) return null;
    const button = canDownload && <KeyButton first={false} reload={reload} />;
    const words = (
        <>
            <p>
                One key opens every backup of this team. Sokmo keeps a copy, encrypted. If you lose this panel and your
                own copy, nobody can open the backups.
            </p>
            <p>
                <Time at={backupKey.downloaded_at} prefix="Last downloaded " />.
            </p>
            <code className="font-mono text-[11px] [overflow-wrap:anywhere] text-fg-2">{backupKey.public_key}</code>
        </>
    );
    if (!roomy) {
        return (
            <FoldedCard
                icon="ssh-key"
                title="Backup key"
                line={<Time at={backupKey.downloaded_at} prefix="Last downloaded " />}
            >
                <div className="grid gap-2 text-[13px] leading-relaxed text-fg-muted">{words}</div>
                {button && <div className="flex justify-end">{button}</div>}
            </FoldedCard>
        );
    }
    return (
        <Card as="section">
            <CardHeader icon="ssh-key" title="Backup key" actions={button} />
            <CardBody className="grid gap-2 text-[12.5px] leading-relaxed text-fg-muted">{words}</CardBody>
        </Card>
    );
}

/** Says that a server cannot make backups yet, with the way to change that. */
export function ServerLinks({ servers }: { servers: OldServer[] }) {
    return servers.map(({ id, name }, index) => (
        <Fragment key={id}>
            {index > 0 && ', '}
            <Link href={`/servers/${id}`} className="tap-compact text-accent-fg hover:underline">
                {name}
            </Link>
        </Fragment>
    ));
}

/** Moves a server from root to the agent, which backups need. */
export function AgentButton({ server }: { server: OldServer }) {
    const [starting, setStarting] = useState(false);
    return (
        <Button
            size="sm"
            variant="primary"
            loading={server.switching || starting}
            loadingText="Switching"
            onClick={() =>
                router.post(
                    `/servers/${server.id}/agent`,
                    {},
                    { onStart: () => setStarting(true), onFinish: () => setStarting(false) },
                )
            }
        >
            Switch to the agent
        </Button>
    );
}

export const agentWhy =
    'Sokmo connects there as root. Switching replaces its root key with a restricted one, and SSH then accepts keys only.';

export function AgentNotice({ servers }: { servers: OldServer[] }) {
    const { manage } = usePermissions();
    if (servers.length === 0) return null;
    const [server] = servers;
    const one = servers.length === 1;
    return (
        <Banner
            folded
            tone="warn"
            icon="server"
            title={
                one
                    ? `Backups need the Sokmo agent on ${server.name}.`
                    : `Backups need the Sokmo agent on ${plural(servers.length, 'server')}.`
            }
            actions={one && manage && <AgentButton server={server} />}
        >
            {!manage ? (
                'Ask an owner or admin to switch.'
            ) : one ? (
                agentWhy
            ) : (
                <>
                    Switch them on their pages: <ServerLinks servers={servers} />.
                </>
            )}
        </Banner>
    );
}

/** "2 of 3 sites have a good backup from the last 24 hours." */
export function backedUpWords({ sites, fresh }: BackupSummary): string {
    const what = 'good backup from the last 24 hours.';
    if (sites === 1) return `Your site has ${fresh === 1 ? 'a' : 'no'} ${what}`;
    if (fresh === sites) return `All ${formatNumber(sites)} sites have a ${what}`;
    if (fresh === 0) return `None of ${formatNumber(sites)} sites has a ${what}`;
    return `${formatNumber(fresh)} of ${formatNumber(sites)} sites have a ${what}`;
}

/** Why a backup has not started yet. */
export function waitingFor(backup: Backup) {
    if (backup.deploy_stops >= 2) {
        return 'Deploys stopped it twice. It waits until the site had no deploy for 30 minutes.';
    }
    if (backup.deploy_stops === 1) {
        return 'A deploy stopped it. It runs again when the deploy is done.';
    }
    if (backup.attempt > 1) {
        return (
            <>
                The first try failed. The second one starts{' '}
                {backup.start_after ? <Time at={backup.start_after} mode="datetime" prefix="after " /> : 'soon'}.
            </>
        );
    }
    return 'Waiting to start. A deploy of this site or another backup on the server can go first.';
}

/** What a press on a copy opens. Only one of these is open at a time. */
type Asked = { what: 'details' | 'restore' | 'hand' | 'delete'; backup: Backup };

interface DialogOptions {
    /** The backups on the page: they stay fresh in an open dialog. */
    backups: Backup[];
    canManage: boolean;
    /** Why no restore can start now. */
    restoreBlocked?: string;
    disk?: BackupDisk | null;
    /** Brings the list of copies into view, on a page that has one for a single site. */
    onOlder?: () => void;
    /** For a person who can make a copy now, and why not at this moment. */
    starting?: { storage: StorageOption[]; blocked?: string };
}

/** The details of a copy, and what a person can do with it from there. */
export function useBackupDialogs({
    backups,
    canManage,
    restoreBlocked,
    disk = null,
    onOlder,
    starting,
}: DialogOptions) {
    const [startFor, setStartFor] = useState<string | null>(null);
    const [sending, setSending] = useState(false);
    const [asked, setAsked] = useState<Asked | null>(null);
    const fresh = asked && (backups.find(({ id }) => id === asked.backup.id) ?? asked.backup);
    const of = (what: Asked['what']) => (asked?.what === what ? fresh : null);
    const ask = (what: Asked['what'], backup: Backup) => setAsked({ what, backup });
    const close = () => setAsked(null);
    const restoring = of('restore');
    const storage = starting?.storage ?? [];
    function start(siteId: string) {
        close();
        if (storage.length !== 1) {
            setStartFor(siteId);
            return;
        }
        // With one place to send it to, there is nothing to ask.
        router.post(
            `/sites/${siteId}/backups`,
            { storage: storage[0].id },
            {
                preserveScroll: true,
                preserveState: true,
                onStart: () => setSending(true),
                onError: (errors) =>
                    notify('error', Object.values(errors)[0] ?? 'Couldn’t start the backup. Try again.'),
                onFinish: () => setSending(false),
            },
        );
    }
    return {
        ask,
        start,
        /** A backup that needed no question is on its way to the panel. */
        sending,
        /** Whether `start` opens a question first. */
        asks: storage.length > 1,
        dialogs: (
            <>
                <DetailsDialog
                    backup={of('details')}
                    backups={backups}
                    canManage={canManage}
                    restoreBlocked={restoreBlocked}
                    starting={starting}
                    onStart={start}
                    onAsk={ask}
                    onClose={close}
                />
                <RestoreStartDialog
                    backup={restoring}
                    disk={disk}
                    onOlder={restoring && olderCopy(restoring, backups) ? onOlder : undefined}
                    onClose={close}
                />
                <RestoreDialog backup={of('hand')} onClose={close} />
                <DeleteDialog backup={of('delete')} onClose={close} />
                {starting && (
                    <StartDialog siteId={startFor} onClose={() => setStartFor(null)} storage={starting.storage} />
                )}
            </>
        ),
    };
}

export const canRestore = (backup: Backup, canManage: boolean) =>
    backup.status === 'succeeded' && canManage && backup.storage !== null && backup.site_id !== null;

/** The state of a copy as a night has it, so that lists and nights show the same shapes. */
function markOf(backup: Backup): NightState {
    switch (backup.status) {
        case 'succeeded':
            return backup.tested_at ? 'tested' : 'saved';
        case 'failed':
            return 'failed';
        case 'stopped':
            return 'missed';
        case 'running':
            return 'running';
        case 'queued':
            return 'due';
        default:
            return 'unknown';
    }
}

function stateWords(backup: Backup): string {
    if (backup.status === 'succeeded') return backup.tested_at ? 'Saved, tested' : 'Saved';
    return lookFor(backupStatus, backup.status).label;
}

interface BackupListProps {
    backups: Backup[];
    /** Name the site on each row, for the list of the whole team. */
    showSite?: boolean;
    canStop: boolean;
    onOpen: (backup: Backup) => void;
}

/** Up to this many rows are there at once. The newest matter most. */
const FEW = 5;

export function BackupList({ backups, showSite = false, canStop, onOpen }: BackupListProps) {
    const [whole, setWhole] = useState(false);
    const list = useRef<HTMLOListElement>(null);
    const short = !showSite && !whole && backups.length > FEW;

    function showAll() {
        flushSync(() => setWhole(true));
        // The button is gone, so the keyboard goes on at the first new row.
        list.current?.children[FEW]?.querySelector<HTMLElement>('button')?.focus({ preventScroll: true });
    }

    return (
        <>
            <ol ref={list} className="flex flex-col divide-y divide-line-muted">
                {(short ? backups.slice(0, FEW) : backups).map((backup) => (
                    <BackupRow
                        key={backup.id}
                        backup={backup}
                        showSite={showSite}
                        canStop={canStop}
                        onOpen={() => onOpen(backup)}
                    />
                ))}
            </ol>
            {short && (
                <div className="border-t border-line px-4 py-2">
                    <Button size="sm" variant="invisible" onClick={showAll} className="-ml-2.5">
                        Show {plural(backups.length - FEW, 'more copy', 'more copies')}
                    </Button>
                </div>
            )}
        </>
    );
}

/** One line: when, how large, and how it went. A press shows the rest. */
function BackupRow({
    backup,
    showSite,
    canStop,
    onOpen,
}: {
    backup: Backup;
    showSite: boolean;
    canStop: boolean;
    onOpen: () => void;
}) {
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const mark = markOf(backup);
    const active = backupActive(backup);
    const unknown = backup.status === 'unknown';
    const bytes = ['succeeded', 'running'].includes(backup.status) ? backup.bytes : null;
    const at = backup.started_at ?? backup.created_at;

    function stop() {
        router.delete(`/backups/${backup.id}/run`, {
            preserveScroll: true,
            onStart: () => {
                setBusy(true);
                setError(null);
            },
            onError: (errors) => setError(Object.values(errors)[0] ?? 'Couldn’t stop the backup. Try again.'),
            onFinish: () => setBusy(false),
        });
    }

    return (
        <li aria-label={`Backup of ${backup.domain}`} className="relative flex flex-col gap-1.5 px-4 py-1.5">
            <div className="flex min-h-8 items-center gap-3 max-sm:gap-2 pointer-coarse:min-h-10">
                <StateMark state={mark} />
                <button
                    type="button"
                    disabled={unknown}
                    aria-haspopup={unknown ? undefined : 'dialog'}
                    onClick={onOpen}
                    className={cn(
                        'stretch-link grid min-w-0 flex-1 content-center items-baseline gap-x-3 text-left text-[12.5px]',
                        showSite
                            ? 'grid-cols-[minmax(0,1fr)_auto] sm:grid-cols-[minmax(0,1fr)_8.5rem_5rem]'
                            : 'grid-cols-[minmax(0,1fr)_auto] sm:grid-cols-[minmax(0,1fr)_5rem]',
                    )}
                >
                    {showSite && (
                        <span className="-my-1 min-w-0 truncate py-1 font-medium text-fg" title={backup.site_name}>
                            {backup.site_name}
                            {backup.site_id === null && <span className="font-normal text-fg-muted"> (removed)</span>}
                        </span>
                    )}
                    <span
                        className={cn(
                            'nums sm:whitespace-nowrap',
                            showSite ? 'text-fg-muted max-sm:order-3 max-sm:col-span-2' : 'text-fg',
                        )}
                    >
                        <Time
                            at={at}
                            mode="near"
                            className={cn(
                                'max-sm:whitespace-normal',
                                !showSite && 'inline-block first-letter:uppercase',
                            )}
                        />
                    </span>
                    <span
                        className={cn(
                            'nums text-right whitespace-nowrap text-fg-muted',
                            // Beside the button there is no room for it, and the card above says it.
                            active && !showSite && 'max-sm:hidden',
                        )}
                        title={bytes !== null ? exactBytes(bytes) : undefined}
                    >
                        {bytes !== null && formatBytes(bytes)}
                    </span>
                </button>
                <span
                    className={cn(
                        'w-24 shrink-0 text-[12px] whitespace-nowrap max-sm:w-auto',
                        covered(mark) ? 'text-fg-muted' : toneText[nightWords[mark].tone],
                    )}
                >
                    {stateWords(backup)}
                </span>
                {active && canStop ? (
                    <Button
                        size="sm"
                        variant="default"
                        loading={busy}
                        loadingText="Stopping"
                        onClick={stop}
                        className="relative z-[1]"
                    >
                        Stop
                    </Button>
                ) : (
                    !unknown && <ChevronRight size={14} aria-hidden="true" className="shrink-0 text-fg-subtle" />
                )}
            </div>
            {backup.status === 'queued' && <p className="pb-1 pl-7 text-[12px] text-fg-muted">{waitingFor(backup)}</p>}
            {active && backup.error && (
                <p className="pb-1 pl-7 text-[12px] [overflow-wrap:anywhere] text-attention-fg">{backup.error}</p>
            )}
            <FormAlert messages={[error]} />
        </li>
    );
}

/** How many copies the picture of sizes compares. */
const COMPARED = 14;

/** Everything about one copy: how far it came, whether it is tested, and what to do with it. */
function DetailsDialog({
    backup,
    backups,
    canManage,
    restoreBlocked,
    starting,
    onStart,
    onAsk,
    onClose,
}: {
    backup: Backup | null;
    backups: Backup[];
    canManage: boolean;
    restoreBlocked?: string;
    starting: DialogOptions['starting'];
    onStart: (siteId: string) => void;
    onAsk: (what: Asked['what'], backup: Backup) => void;
    onClose: () => void;
}) {
    const shown = useShown(backup);
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const saved = shown?.status === 'succeeded';
    const nothingSaved = shown?.status === 'failed' || shown?.status === 'stopped';
    const again = nothingSaved && starting && starting.storage.length > 0 ? shown.site_id : null;
    const mark = shown && markOf(shown);

    function close() {
        setError(null);
        onClose();
    }

    function go(what: Asked['what']) {
        if (!shown) return;
        setError(null);
        onAsk(what, shown);
    }

    async function download() {
        if (!shown) return;
        setBusy(true);
        setError(null);
        try {
            const { url } = await panelJson<{ url: string }>({ method: 'post', url: `/backups/${shown.id}/download` });
            window.location.assign(url);
        } catch (error) {
            setError(reason(error, 'Couldn’t make the download link. Try again.'));
        } finally {
            setBusy(false);
        }
    }

    return (
        <Dialog
            open={backup !== null}
            onClose={close}
            closeButton
            size="lg"
            title={
                shown && (
                    <>
                        Backup of <Time at={shown.started_at ?? shown.created_at} mode="near" />
                    </>
                )
            }
            description={
                shown &&
                mark && (
                    <span className="flex flex-wrap items-center gap-x-2">
                        <StateMark state={mark} size={14} />
                        <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">
                            <span className={saved ? undefined : toneText[nightWords[mark].tone]}>
                                {stateWords(shown)}
                            </span>{' '}
                            · {shown.site_name}
                        </span>
                    </span>
                )
            }
        >
            {shown && (
                <>
                    <div className="rounded-lg border border-line bg-subtle p-3">
                        <BackupWay backup={shown} />
                    </div>
                    {shown.error && (
                        <p
                            className={cn(
                                'text-[12.5px] leading-relaxed [overflow-wrap:anywhere]',
                                shown.status === 'failed' ? 'text-danger-fg' : 'text-fg-2',
                            )}
                        >
                            {shown.error}
                            {shown.status === 'failed' && stoppedAt(shown) === null && (
                                <span className="text-fg-muted"> The reason does not say how far it came.</span>
                            )}
                        </p>
                    )}
                    {shown.status === 'queued' && <p className="text-[12.5px] text-fg-muted">{waitingFor(shown)}</p>}
                    {shown.status === 'expired' && !shown.error && (
                        <p className="text-[12.5px] text-fg-muted">Past its time. Its file is being deleted.</p>
                    )}
                    {saved && <SizeBars copies={sizesUpTo(shown, backups, COMPARED)} />}
                    {saved && (
                        <p className="flex items-start gap-2 text-[12.5px] leading-relaxed text-fg-2">
                            <StepIcon state={shown.tested_at ? 'ok' : 'pending'} className="mt-[3px]" />
                            <span>
                                {shown.tested_at ? (
                                    <>
                                        Tested <Time at={shown.tested_at} />: a restore gave{' '}
                                        {shown.tested_tables !== null && shown.tested_rows !== null
                                            ? `${plural(shown.tested_tables, 'table')} and ${plural(shown.tested_rows, 'row')}`
                                            : 'every table'}
                                        .
                                    </>
                                ) : shown.restore_off ? (
                                    'Not tested yet. A restore test reads it into a database of its own.'
                                ) : (
                                    'Not tested yet. A restore tests it, and the site keeps its own database meanwhile.'
                                )}
                            </span>
                        </p>
                    )}
                    {saved && shown.unsteady.length > 0 && (
                        <p className="text-[12.5px] leading-relaxed [overflow-wrap:anywhere] text-fg-2">
                            {plural(shown.unsteady.length, 'table')} without InnoDB: {formatList(shown.unsteady)}.{' '}
                            {partName(shown.program)} cannot hold {shown.unsteady.length === 1 ? 'it' : 'them'} still,
                            so what the app wrote during the backup may be there in part.
                        </p>
                    )}
                    {canRestore(shown, canManage) && shown.restore_off && (
                        <p className="text-[12.5px] leading-relaxed text-fg-muted">{shown.restore_off}</p>
                    )}
                    <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1 border-t border-line pt-3 text-[12px]">
                        <dt className="text-fg-muted">Started by</dt>
                        <dd className="[overflow-wrap:anywhere] text-fg-2">
                            {shown.trigger === 'schedule' ? 'The schedule' : shown.actor}
                            {shown.attempt > 1 && ', second try'}
                        </dd>
                        {saved && shown.object_key && (
                            <>
                                <dt className="text-fg-muted">File</dt>
                                <dd className="font-mono text-[11px] leading-[18px] [overflow-wrap:anywhere] text-fg-2">
                                    {shown.object_key}
                                    {carriesTime(shown.object_key) && <span className="text-fg-muted"> (UTC)</span>}
                                </dd>
                            </>
                        )}
                        {shown.site_id && (
                            <>
                                <dt className="text-fg-muted">Site</dt>
                                <dd className="[overflow-wrap:anywhere]">
                                    <Link
                                        href={`/sites/${shown.site_id}/backups`}
                                        className="tap-compact text-accent-fg hover:underline"
                                    >
                                        {shown.domain}
                                    </Link>
                                </dd>
                            </>
                        )}
                    </dl>
                    <FormAlert messages={[error]} />
                    <ActionBar
                        className={
                            // Four buttons in a row would break their words on a phone.
                            saved && canManage
                                ? 'max-sm:grid max-sm:grid-cols-2 max-sm:[&>:last-child:nth-child(odd)]:col-span-2'
                                : undefined
                        }
                    >
                        {!backupActive(shown) && canManage && (
                            <Button variant={nothingSaved ? 'default' : 'danger'} onClick={() => go('delete')}>
                                {nothingSaved ? 'Remove from list' : 'Delete'}
                            </Button>
                        )}
                        {again !== null && (
                            <Button
                                variant="primary"
                                icon="backup"
                                disabled={starting?.blocked !== undefined}
                                title={starting?.blocked}
                                onClick={() => onStart(again)}
                            >
                                Back up now
                            </Button>
                        )}
                        {saved && (
                            <Button variant="default" onClick={() => go('hand')}>
                                By hand
                            </Button>
                        )}
                        {saved && canManage && shown.storage && (
                            <Button variant="default" loading={busy} loadingText="Preparing" onClick={download}>
                                Download
                            </Button>
                        )}
                        {canRestore(shown, canManage) && (
                            <Button
                                variant="primary"
                                disabled={Boolean(restoreBlocked ?? shown.restore_off)}
                                title={restoreBlocked ?? shown.restore_off ?? undefined}
                                onClick={() => go('restore')}
                            >
                                Restore
                            </Button>
                        )}
                    </ActionBar>
                </>
            )}
        </Dialog>
    );
}

const plain = /^[\w.-]+$/;

/** One word of a shell command. */
const word = (value: string) => (plain.test(value) ? value : `'${value.replaceAll("'", `'\\''`)}'`);

function RestoreDialog({ backup, onClose }: { backup: Backup | null; onClose: () => void }) {
    const shown = useShown(backup);
    const database = word(`${shown?.database ?? ''}_restored`);
    const steps = byHand(shown?.program ?? 'postgresql', word(shown?.file_name ?? ''), database);
    return (
        <Dialog
            open={backup !== null}
            onClose={onClose}
            closeButton
            size="lg"
            title="Restore by hand"
            description={
                shown?.program === 'postgresql'
                    ? 'This makes a new database next to the old one. Nothing you have is changed.'
                    : 'Steps 1 to 4 make a new database next to the old one, and change nothing you have.'
            }
        >
            <ol className="flex list-decimal flex-col gap-4 pl-5 text-[12.5px] leading-relaxed text-fg-2 marker:text-fg-subtle [&>li>*+*]:mt-2">
                <li>
                    <p>
                        Download the backup, and get your backup key. Put both in one folder on a machine with{' '}
                        {shown && readBy(shown)} or newer and{' '}
                        <a
                            href="https://age-encryption.org"
                            target="_blank"
                            rel="noopener noreferrer"
                            className="tap-compact text-fg underline"
                        >
                            age
                        </a>
                        .
                    </p>
                </li>
                <li>
                    <p>Open the backup with your key.</p>
                    <CommandBox label="Copy the open command" value={steps.open} />
                </li>
                <li>
                    <p>Make a new database and restore into it.</p>
                    <CommandBox label="Copy the restore command" value={steps.restore} />
                    <p>
                        If there is a database with this name already, the command stops and changes nothing. Write
                        another name in both places and run it again.
                    </p>
                </li>
                {shown?.program === 'postgresql' ? (
                    <li>
                        <p>
                            Look at your newest records to check it. Then delete{' '}
                            <code className="font-mono text-[11px] text-fg">{steps.file}</code>: it is not encrypted.
                        </p>
                    </li>
                ) : (
                    <>
                        <li>
                            <p>Look at your newest records to check it.</p>
                        </li>
                        <li>
                            <p>
                                Put the data back under the name of the old database. If the app used the new one, Sokmo
                                would go on with backups of the old one.
                            </p>
                            <GuideLink to="data-back" />
                            <p>
                                Delete <code className="font-mono text-[11px] text-fg">{steps.file}</code> after that:
                                it is not encrypted.
                            </p>
                        </li>
                    </>
                )}
            </ol>
        </Dialog>
    );
}

function DeleteDialog({ backup, onClose }: { backup: Backup | null; onClose: () => void }) {
    const shown = useShown(backup);
    const [keepFile, setKeepFile] = useState(false);
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const saved = shown?.status === 'succeeded' || shown?.status === 'expired';
    const reachable = shown?.storage !== null;
    const listOnly = saved && (keepFile || !reachable);

    function close() {
        setKeepFile(false);
        setError(null);
        onClose();
    }

    function remove() {
        if (!backup) return;
        router.delete(`/backups/${backup.id}`, {
            data: { keep_file: listOnly },
            preserveScroll: true,
            onStart: () => {
                setBusy(true);
                setError(null);
            },
            onSuccess: close,
            onError: (errors) => setError(Object.values(errors)[0] ?? 'Couldn’t delete the backup. Try again.'),
            onFinish: () => setBusy(false),
        });
    }

    return (
        <Dialog
            open={backup !== null}
            onClose={close}
            locked={busy}
            title={saved ? `Delete this backup of ${shown?.domain}?` : 'Remove this entry?'}
            description={
                !saved
                    ? 'It holds no backup. Only the entry in the list goes away.'
                    : listOnly
                      ? 'The file stays in the bucket, but Sokmo forgets it.'
                      : 'The file is deleted from the bucket. You can’t undo this.'
            }
        >
            {saved && reachable && (
                <CheckboxCard
                    label="Only remove it from this list"
                    description="For a bucket that is gone, or a file you want to keep there."
                    checked={keepFile}
                    onCheckedChange={setKeepFile}
                    disabled={busy}
                />
            )}
            <FormAlert messages={[error]} />
            <ActionBar cancel={close} busy={busy} focusCancel>
                <Button
                    variant={saved ? 'destructive' : 'primary'}
                    loading={busy}
                    loadingText={saved && !listOnly ? 'Deleting' : 'Removing'}
                    onClick={remove}
                >
                    {saved && !listOnly ? 'Delete backup' : 'Remove from list'}
                </Button>
            </ActionBar>
        </Dialog>
    );
}
