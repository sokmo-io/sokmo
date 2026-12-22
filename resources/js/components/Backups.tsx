import { HttpResponseError } from '@inertiajs/core';
import { Link, router } from '@inertiajs/react';
import { Fragment, useRef, useState } from 'react';
import { flushSync } from 'react-dom';

import { ActionBar } from '@/components/ActionBar';
import { StatusPill } from '@/components/Badge';
import { Banner } from '@/components/Banner';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { CheckboxCard } from '@/components/Checkbox';
import { CommandBox } from '@/components/CommandBox';
import { Dialog } from '@/components/Dialog';
import { FormAlert } from '@/components/FormAlert';
import { Menu, type MenuItem } from '@/components/Menu';
import { RestoreStartDialog, useShown } from '@/components/Restore';
import { StatusChip } from '@/components/SettingsNav';
import { Time } from '@/components/Time';
import { usePermissions } from '@/hooks/usePermissions';
import { cn } from '@/lib/cn';
import { exactBytes, formatBytes, formatDuration, formatNumber, plural } from '@/lib/format';
import { panelJson } from '@/lib/panelHttp';
import { backupStatus, lookFor } from '@/lib/status';
import type { Backup, BackupKey, BackupSummary, OldServer } from '@/types/models';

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

function saveFile(name: string, content: string) {
    const url = URL.createObjectURL(new Blob([content], { type: 'text/plain' }));
    const link = document.createElement('a');
    link.href = url;
    link.download = name;
    link.click();
    // Some browsers read it only after the click is over.
    window.setTimeout(() => URL.revokeObjectURL(url), 60_000);
}

/** Saves the team's key as a file, then reloads what the page says about it. */
function KeyButton({ first, reload }: { first: boolean; reload: string[] }) {
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);

    async function download() {
        setBusy(true);
        setError(null);
        try {
            const file = await panelJson<{ name: string; content: string }>({ method: 'post', url: '/backups/key' });
            saveFile(file.name, file.content);
            router.reload({ only: reload });
        } catch (error) {
            setError(reason(error, 'Couldn’t get the key. Try again.'));
        } finally {
            setBusy(false);
        }
    }

    return (
        <div className="flex flex-col items-end gap-2">
            <Button
                size="sm"
                variant={first ? 'primary' : 'default'}
                loading={busy}
                loadingText="Preparing…"
                onClick={download}
            >
                {first ? 'Download the key' : 'Download again'}
            </Button>
            <FormAlert messages={[error]} />
        </div>
    );
}

interface KeyProps {
    backupKey: BackupKey | null;
    canDownload: boolean;
    /** The props that change once the key is saved. */
    reload: string[];
}

/** The step before the first backup. Shows nothing once the owner has the key. */
export function KeyNotice({ backupKey, canDownload, reload }: KeyProps) {
    if (backupKey?.downloaded_at) return null;
    return (
        <Banner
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
    if (!backupKey?.downloaded_at) return null;
    return (
        <Card as="section">
            <CardHeader
                icon="ssh-key"
                title="Backup key"
                actions={canDownload && <KeyButton first={false} reload={reload} />}
            />
            <div className="grid gap-2 px-4 pb-4 text-[12.5px] leading-relaxed text-fg-muted">
                <p>
                    One key opens every backup of this team. Sokmo keeps a copy, encrypted. If you lose this panel and
                    your own copy, nobody can open the backups.
                </p>
                <p>
                    <Time at={backupKey.downloaded_at} prefix="Last downloaded " />.
                </p>
                <code className="font-mono text-[11px] [overflow-wrap:anywhere] text-fg-2">{backupKey.public_key}</code>
            </div>
        </Card>
    );
}

/** Says that a server cannot make backups yet, with the way to change that. */
export function AgentNotice({ servers }: { servers: OldServer[] }) {
    const { manage } = usePermissions();
    const [starting, setStarting] = useState(false);
    if (servers.length === 0) return null;
    const [server] = servers;
    const one = servers.length === 1;
    return (
        <Banner
            tone="warn"
            icon="server"
            title={
                one
                    ? `Backups need the Sokmo agent on ${server.name}.`
                    : `Backups need the Sokmo agent on ${plural(servers.length, 'server')}.`
            }
            actions={
                one &&
                manage && (
                    <Button
                        size="sm"
                        variant="primary"
                        loading={server.switching || starting}
                        loadingText="Switching…"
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
                )
            }
        >
            {!manage ? (
                'Ask an owner or admin to switch.'
            ) : one ? (
                'Sokmo connects there as root. Switching replaces its root key with a restricted one, and SSH then accepts keys only.'
            ) : (
                <>
                    Switch them on their pages:{' '}
                    {servers.map(({ id, name }, index) => (
                        <Fragment key={id}>
                            {index > 0 && ', '}
                            <Link href={`/servers/${id}`} className="tap-compact text-accent-fg hover:underline">
                                {name}
                            </Link>
                        </Fragment>
                    ))}
                    .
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
function waitingFor(backup: Backup) {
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
    return 'Starts soon. A deploy or another backup on the same server goes first.';
}

interface BackupListProps {
    backups: Backup[];
    /** Name the site on each row, for the list of the whole team. */
    showSite?: boolean;
    canStop: boolean;
    canManage: boolean;
    /** Why no restore can start now. */
    restoreBlocked?: string;
}

/** Up to this many rows are there at once. The newest matter most. */
const FEW = 10;

export function BackupList({ backups, showSite = false, canStop, canManage, restoreBlocked }: BackupListProps) {
    const [starting, setStarting] = useState<Backup | null>(null);
    const [restoring, setRestoring] = useState<Backup | null>(null);
    const [whole, setWhole] = useState(false);
    const list = useRef<HTMLOListElement>(null);
    const short = !showSite && !whole && backups.length > FEW;
    // The one most people want has its own button. The others have it in their menu.
    const newest = showSite ? undefined : backups.find((backup) => backup.status === 'succeeded')?.id;
    const [deleting, setDeleting] = useState<Backup | null>(null);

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
                        canManage={canManage}
                        newest={backup.id === newest}
                        restoreBlocked={restoreBlocked}
                        onStart={() => setStarting(backup)}
                        onRestore={() => setRestoring(backup)}
                        onDelete={() => setDeleting(backup)}
                    />
                ))}
            </ol>
            {short && (
                <div className="border-t border-line px-4 py-2">
                    <Button size="sm" variant="invisible" onClick={showAll}>
                        Show {plural(backups.length - FEW, 'more backup')}
                    </Button>
                </div>
            )}
            <RestoreStartDialog backup={starting} onClose={() => setStarting(null)} />
            <RestoreDialog backup={restoring} onClose={() => setRestoring(null)} />
            <DeleteDialog backup={deleting} onClose={() => setDeleting(null)} />
        </>
    );
}

function BackupRow({
    backup,
    showSite,
    canStop,
    canManage,
    newest,
    restoreBlocked,
    onStart,
    onRestore,
    onDelete,
}: {
    backup: Backup;
    showSite: boolean;
    canStop: boolean;
    canManage: boolean;
    newest: boolean;
    restoreBlocked?: string;
    onStart: () => void;
    onRestore: () => void;
    onDelete: () => void;
}) {
    const [busy, setBusy] = useState<'stop' | 'download' | null>(null);
    const [error, setError] = useState<string | null>(null);
    const look = lookFor(backupStatus, backup.status);
    const active = backupActive(backup);
    const saved = backup.status === 'succeeded';
    const at = backup.finished_at ?? backup.created_at;
    const took =
        saved && backup.started_at && backup.finished_at
            ? formatDuration(Date.parse(backup.finished_at) - Date.parse(backup.started_at))
            : null;

    async function download() {
        setBusy('download');
        setError(null);
        try {
            const { url } = await panelJson<{ url: string }>({ method: 'post', url: `/backups/${backup.id}/download` });
            window.location.assign(url);
        } catch (error) {
            setError(reason(error, 'Couldn’t make the download link. Try again.'));
        } finally {
            setBusy(null);
        }
    }

    function stop() {
        router.delete(`/backups/${backup.id}/run`, {
            preserveScroll: true,
            onStart: () => {
                setBusy('stop');
                setError(null);
            },
            onError: (errors) => setError(Object.values(errors)[0] ?? 'Couldn’t stop the backup. Try again.'),
            onFinish: () => setBusy(null),
        });
    }

    const restorable = saved && canManage && backup.storage !== null && backup.site_id !== null;
    const items: MenuItem[] = [
        ...(restorable
            ? [
                  {
                      label: 'Restore',
                      detail: restoreBlocked ?? 'Into a new database first',
                      onSelect: onStart,
                      disabled: restoreBlocked !== undefined,
                  },
              ]
            : []),
        ...(saved && canManage && backup.storage
            ? [{ label: 'Download', detail: 'The encrypted file', onSelect: download, disabled: busy !== null }]
            : []),
        ...(saved ? [{ label: 'Restore by hand', detail: 'The commands to run', onSelect: onRestore }] : []),
        ...(!active && canManage ? [{ label: 'Delete', onSelect: onDelete, danger: true }] : []),
    ];

    return (
        <li aria-label={`Backup of ${backup.domain}`} className="flex flex-col gap-2 px-4 py-3">
            <div className="flex flex-wrap items-start gap-x-3 gap-y-2">
                <div className="flex min-w-0 flex-[1_1_220px] flex-col gap-1">
                    <span className="text-[13px] font-medium [overflow-wrap:anywhere] text-fg">
                        {showSite ? (
                            backup.site_id ? (
                                <Link
                                    href={`/sites/${backup.site_id}?tab=backups`}
                                    className="tap-compact hover:text-accent-fg hover:underline"
                                >
                                    {backup.site_name}
                                </Link>
                            ) : (
                                <>
                                    {backup.site_name} <span className="font-normal text-fg-muted">(site removed)</span>
                                </>
                            )
                        ) : (
                            <Time at={at} mode="datetime" />
                        )}
                    </span>
                    <span className="flex flex-wrap gap-x-3 gap-y-0.5 font-mono text-[11px] text-fg-muted">
                        {backup.bytes !== null && (saved || backup.status === 'running') && (
                            <span title={exactBytes(backup.bytes)} className="num">
                                {formatBytes(backup.bytes)}
                                {backup.status === 'running' && ' sent'}
                            </span>
                        )}
                        {took && <span className="num">took {took}</span>}
                        {backup.postgres_version !== null && <span>PostgreSQL {backup.postgres_version}</span>}
                        <span className="[overflow-wrap:anywhere]">{showSite ? backup.domain : backup.database}</span>
                        <span className="[overflow-wrap:anywhere]">
                            {backup.trigger === 'schedule' ? 'by the schedule' : `by ${backup.actor}`}
                        </span>
                    </span>
                    {saved && backup.object_key && (
                        <span className="font-mono text-[11px] [overflow-wrap:anywhere] text-fg-subtle">
                            {backup.bucket && `${backup.bucket}/`}
                            {backup.object_key}
                        </span>
                    )}
                </div>
                <div className="ml-auto flex items-center gap-2">
                    {showSite && <Time at={at} className="text-[11.5px] text-fg-muted" />}
                    {saved && (
                        <StatusChip tone={backup.tested_at ? 'ok' : 'muted'}>
                            {backup.tested_at ? 'tested' : 'not tested'}
                        </StatusChip>
                    )}
                    <StatusPill tone={look.tone}>{look.label}</StatusPill>
                    {newest && restorable && (
                        <Button
                            size="sm"
                            variant="default"
                            aria-haspopup="dialog"
                            disabled={restoreBlocked !== undefined}
                            title={restoreBlocked}
                            onClick={onStart}
                        >
                            Restore
                        </Button>
                    )}
                    {active && canStop && (
                        <Button
                            size="sm"
                            variant="default"
                            loading={busy === 'stop'}
                            loadingText="Stopping…"
                            onClick={stop}
                        >
                            Stop
                        </Button>
                    )}
                    {items.length > 0 && (
                        <Menu label={`More actions for the backup of ${backup.domain}`} items={items} />
                    )}
                </div>
            </div>
            {backup.status === 'queued' && <p className="text-[12px] text-fg-muted">{waitingFor(backup)}</p>}
            {backup.status === 'expired' && !backup.error && (
                <p className="text-[12px] text-fg-muted">Past its time. Its file is being deleted.</p>
            )}
            {backup.error && (
                <p
                    className={cn(
                        'text-[12px] leading-normal [overflow-wrap:anywhere]',
                        backup.status === 'failed' ? 'text-danger-fg' : 'text-fg-muted',
                    )}
                >
                    {backup.error}
                </p>
            )}
            <FormAlert messages={[error]} />
        </li>
    );
}

const plain = /^[\w.-]+$/;

/** One word of a shell command. */
const word = (value: string) => (plain.test(value) ? value : `'${value.replaceAll("'", `'\\''`)}'`);

function RestoreDialog({ backup, onClose }: { backup: Backup | null; onClose: () => void }) {
    const shown = useShown(backup);
    const file = word(shown?.file_name ?? '');
    const database = word(`${shown?.database ?? ''}_restored`);
    return (
        <Dialog
            open={backup !== null}
            onClose={onClose}
            closeButton
            className="w-[min(640px,calc(100vw-2rem))]"
            title="Restore by hand"
            description="This makes a new database next to the old one. Nothing you have is changed."
        >
            <ol className="flex list-decimal flex-col gap-4 pl-5 text-[12.5px] leading-relaxed text-fg-2 marker:text-fg-subtle [&>li>*+*]:mt-2">
                <li>
                    <p>
                        Download the backup, and get your backup key. Put both in one folder on a machine with
                        PostgreSQL {shown?.postgres_version ?? ''} or newer and{' '}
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
                    <CommandBox
                        label="Copy the command that opens the backup"
                        value={`age --decrypt -i sokmo-backup-key.txt -o restore.dump ${file}`}
                    />
                </li>
                <li>
                    <p>Make an empty database.</p>
                    <CommandBox
                        label="Copy the command that makes a database"
                        value={`createdb -T template0 ${database}`}
                    />
                </li>
                <li>
                    <p>Restore into it.</p>
                    <CommandBox
                        label="Copy the restore command"
                        value={`pg_restore --no-owner --no-privileges --exit-on-error -d ${database} restore.dump`}
                    />
                </li>
                <li>
                    <p>
                        Look at your newest records to check it. Then delete{' '}
                        <code className="font-mono text-[11px] text-fg">restore.dump</code>: it is not encrypted.
                    </p>
                </li>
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
                <Button variant="destructive" loading={busy} loadingText="Deleting…" onClick={remove}>
                    {saved && !listOnly ? 'Delete backup' : 'Remove from list'}
                </Button>
            </ActionBar>
        </Dialog>
    );
}
