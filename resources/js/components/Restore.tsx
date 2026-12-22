import { router, useForm } from '@inertiajs/react';
import { useLayoutEffect, useRef, useState, type FormEvent, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { StatusPill } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { Icon } from '@/components/Icon';
import { StatusChip } from '@/components/SettingsNav';
import { Time } from '@/components/Time';
import { cn } from '@/lib/cn';
import { exactBytes, formatBytes, formatClock, formatNumber, plural } from '@/lib/format';
import { lookFor, restoreStatus } from '@/lib/status';
import type { Backup, Restore, RestoreLine, RestoreStatus } from '@/types/models';

const moving: RestoreStatus[] = ['queued', 'restoring', 'switching', 'returning', 'removing'];
const over: RestoreStatus[] = ['failed', 'stopped', 'removed'];

/** A server works for it, so the page keeps asking. */
export const restoreMoving = (restore: Restore | null) => restore !== null && moving.includes(restore.status);

/** There is a second database, or one is on its way. The site can have only one. */
export const restoreOpen = (restore: Restore | null) => restore !== null && !over.includes(restore.status);

/** Keeps what a dialog shows until it has closed. */
export function useShown<T>(value: T | null): T | null {
    const [shown, setShown] = useState(value);
    if (value && value !== shown) setShown(value);
    return value ?? shown;
}

/** One request at a time, and the first thing that is wrong with it. */
function useAsk() {
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);
    return {
        busy,
        error,
        clear: () => setError(null),
        visit: (onSuccess?: () => void) => ({
            preserveScroll: true,
            onStart: () => {
                setBusy(true);
                setError(null);
            },
            onSuccess,
            onError: (errors: Record<string, string>) =>
                setError(Object.values(errors)[0] ?? 'That did not work. Try again.'),
            onFinish: () => setBusy(false),
        }),
    };
}

export function RestoreStartDialog({ backup, onClose }: { backup: Backup | null; onClose: () => void }) {
    const shown = useShown(backup);
    const { busy, error, clear, visit } = useAsk();

    function close() {
        clear();
        onClose();
    }

    return (
        <Dialog
            open={backup !== null}
            onClose={close}
            locked={busy}
            title="Restore this backup?"
            description="It goes into a new database first. The site keeps its own until you switch."
        >
            {shown && (
                <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1.5 text-[12.5px]">
                    <dt className="text-fg-muted">Site</dt>
                    <dd className="[overflow-wrap:anywhere] text-fg">{shown.site_name}</dd>
                    <dt className="text-fg-muted">Backup of</dt>
                    <dd className="text-fg">
                        <Time at={shown.started_at ?? shown.created_at} mode="datetime" />
                        {shown.bytes !== null && <span className="text-fg-muted">, {formatBytes(shown.bytes)}</span>}
                    </dd>
                </dl>
            )}
            <p className="text-[12.5px] leading-relaxed text-fg-muted">
                The server needs free disk space for a second copy. Sokmo looks at that first.
            </p>
            <FormAlert messages={[error]} />
            <ActionBar cancel={close} busy={busy}>
                <Button
                    variant="primary"
                    loading={busy}
                    loadingText="Starting…"
                    onClick={() => backup && router.post(`/backups/${backup.id}/restore`, {}, visit(close))}
                >
                    Restore
                </Button>
            </ActionBar>
        </Dialog>
    );
}

export function RestoreCard({
    restore,
    siteName,
    canManage,
}: {
    restore: Restore;
    siteName: string;
    canManage: boolean;
}) {
    const [asking, setAsking] = useState<'switch' | 'remove' | null>(null);
    const { busy, error, visit } = useAsk();
    const look = lookFor(restoreStatus, restore.status);
    const { status } = restore;
    const path = `/restores/${restore.id}`;
    const made = restore.tables !== null;
    // The reason stands above the output, so it is not in there again.
    const lines = restore.log.filter(({ text }, index) => index < restore.log.length - 1 || text !== restore.error);

    return (
        <Card as="section" aria-labelledby="restore-title">
            <CardHeader
                id="restore-title"
                icon="rollback"
                title="Restore"
                description={<Time at={restore.backup_at} mode="datetime" prefix="Backup of " focusable />}
                actions={<StatusPill tone={look.tone}>{look.label}</StatusPill>}
            />
            <div className="flex flex-col gap-3.5 px-4 pb-4">
                <p className="text-[13px] leading-relaxed text-fg" role="status">
                    {sentence(restore)}
                </p>
                {status === 'restoring' && <Progress restore={restore} />}
                {made && !over.includes(status) && <Databases restore={restore} />}
                {restore.error && (
                    <p
                        className={cn(
                            'text-[12.5px] leading-normal [overflow-wrap:anywhere]',
                            moving.includes(status) || status === 'stopped' ? 'text-attention-fg' : 'text-danger-fg',
                        )}
                    >
                        {restore.error}
                    </p>
                )}
                {lines.length > 0 && <Output lines={lines} live={moving.includes(status)} />}
                <FormAlert messages={[error]} />
                {canManage ? (
                    <ActionBar className="flex-wrap">
                        {(status === 'queued' || status === 'restoring') && (
                            <Button
                                variant="default"
                                loading={busy}
                                loadingText="Stopping…"
                                onClick={() => router.delete(`${path}/run`, visit())}
                            >
                                Stop
                            </Button>
                        )}
                        {status === 'ready' && (
                            <>
                                <Button variant="default" aria-haspopup="dialog" onClick={() => setAsking('remove')}>
                                    Remove
                                </Button>
                                <Button variant="primary" aria-haspopup="dialog" onClick={() => setAsking('switch')}>
                                    Switch the site
                                </Button>
                            </>
                        )}
                        {status === 'live' && (
                            <>
                                <Button
                                    variant="default"
                                    aria-haspopup="dialog"
                                    disabled={busy}
                                    onClick={() => setAsking('remove')}
                                >
                                    Remove the old one
                                </Button>
                                <Button
                                    variant="default"
                                    icon="rollback"
                                    loading={busy}
                                    loadingText="Going back…"
                                    onClick={() => router.delete(`${path}/switch`, visit())}
                                >
                                    Go back
                                </Button>
                            </>
                        )}
                        {over.includes(status) && restore.backup_id && (
                            <Button
                                variant="default"
                                loading={busy}
                                loadingText="Starting…"
                                onClick={() => router.post(`/backups/${restore.backup_id}/restore`, {}, visit())}
                            >
                                Try again
                            </Button>
                        )}
                    </ActionBar>
                ) : (
                    restoreOpen(restore) && (
                        <p className="text-[12px] text-fg-muted">Only an owner or admin can go on with it.</p>
                    )
                )}
            </div>
            <SwitchDialog
                open={asking === 'switch'}
                onClose={() => setAsking(null)}
                restore={restore}
                siteName={siteName}
            />
            <RemoveDialog open={asking === 'remove'} onClose={() => setAsking(null)} restore={restore} />
        </Card>
    );
}

function sentence(restore: Restore): ReactNode {
    switch (restore.status) {
        case 'queued':
            return 'Starts soon. Another job on the server goes first.';
        case 'restoring':
            return 'The server fills a new database. The site keeps using its own.';
        case 'ready':
            return 'The backup is restored beside the site’s database. Nothing has changed for the site.';
        case 'switching':
            return 'The two databases change places. The site loses its database for a few seconds.';
        case 'returning':
            return 'The site gets its own database back. It loses its database for a few seconds.';
        case 'live':
            return 'The site uses the restored database. Look at the site, then remove the old one or go back.';
        case 'removing':
            return 'The server removes the database that the site does not use.';
        default:
            return 'The restore did not finish. The site was not touched, and the server kept nothing of it.';
    }
}

/** How much of the backup was read. Indexes and counting come after that, so a full bar is not the end. */
function Progress({ restore }: { restore: Restore }) {
    const read = Math.min(restore.bytes ?? 0, restore.backup_bytes);
    const part = restore.backup_bytes > 0 ? read / restore.backup_bytes : 0;
    return (
        <div className="flex flex-col gap-1.5">
            <div
                role="progressbar"
                aria-label="Backup read"
                aria-valuemin={0}
                aria-valuemax={100}
                aria-valuenow={Math.round(part * 100)}
                className="h-1.5 overflow-hidden rounded-full bg-line-strong/50"
            >
                <div
                    className="ui-stripes h-full w-full origin-left rounded-full transition-transform duration-300 ease-out motion-reduce:transition-none"
                    style={{ transform: `scaleX(${part})` }}
                />
            </div>
            <p className="num font-mono text-[11px] text-fg-muted">
                {formatBytes(read)} of {formatBytes(restore.backup_bytes)} read
            </p>
        </div>
    );
}

/** The two databases side by side. The one the site uses is marked, and the mark moves with a switch. */
function Databases({ restore }: { restore: Restore }) {
    const live = restore.status === 'live' || (restore.kept_name !== null && restore.switched_at !== null);
    return (
        <ul className="grid gap-2 sm:grid-cols-2" aria-label="Databases">
            <DatabaseTile
                title={live ? 'From before' : 'Now'}
                name={live ? restore.kept_name! : restore.database}
                used={!live}
                tables={restore.live_tables}
                bytes={restore.live_bytes}
            />
            <DatabaseTile
                title="From the backup"
                name={live ? restore.database : restore.restored_name}
                used={live}
                tables={restore.tables}
                rows={restore.rows}
                bytes={restore.restored_bytes}
            />
        </ul>
    );
}

function DatabaseTile({
    title,
    name,
    used,
    tables,
    rows,
    bytes,
}: {
    title: string;
    name: string;
    used: boolean;
    tables: number | null;
    rows?: number | null;
    bytes: number | null;
}) {
    return (
        <li
            className={cn(
                'flex min-w-0 flex-col gap-1.5 rounded-md border px-3 py-2.5 transition-colors duration-200',
                used ? 'border-success-line bg-success-muted' : 'border-line bg-subtle',
            )}
        >
            <span className="flex min-h-[22px] flex-wrap items-center gap-x-2 gap-y-1">
                <Icon name="database" size={14} className="shrink-0 text-fg-2" />
                <span className="text-[12.5px] font-medium text-fg">{title}</span>
                {used && (
                    <StatusChip tone="ok" className="ml-auto">
                        the site uses this
                    </StatusChip>
                )}
            </span>
            <span className="font-mono text-[11px] [overflow-wrap:anywhere] text-fg-2">{name}</span>
            <span className="num flex flex-wrap gap-x-3 font-mono text-[11px] text-fg-muted">
                {tables !== null && <span>{plural(tables, 'table')}</span>}
                {rows !== null && rows !== undefined && <span>{plural(rows, 'row')}</span>}
                {bytes !== null && <span title={exactBytes(bytes)}>{formatBytes(bytes)}</span>}
            </span>
        </li>
    );
}

const lineTone: Record<RestoreLine['tone'], string> = {
    step: 'text-code-fg',
    good: 'text-success-fg',
    bad: 'text-danger-fg',
};

function Output({ lines, live }: { lines: RestoreLine[]; live: boolean }) {
    const box = useRef<HTMLOListElement>(null);
    useLayoutEffect(() => {
        if (box.current) box.current.scrollTop = box.current.scrollHeight;
    }, [lines.length]);
    return (
        <ol
            ref={box}
            tabIndex={0}
            aria-label="Output"
            className="max-h-48 overflow-auto overscroll-contain rounded-md bg-code px-3 py-2.5 font-mono text-xs leading-relaxed"
        >
            {lines.map((line, index) => {
                const now = live && index === lines.length - 1 && line.tone === 'step';
                return (
                    <li key={index} className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-3">
                        <time dateTime={line.at} className="num text-code-muted">
                            {formatClock(line.at)}
                        </time>
                        <span className={cn('[overflow-wrap:anywhere]', now ? 'text-info-fg' : lineTone[line.tone])}>
                            {line.text}
                            {now && '…'}
                        </span>
                    </li>
                );
            })}
        </ol>
    );
}

function SwitchDialog({
    open,
    onClose,
    restore,
    siteName,
}: {
    open: boolean;
    onClose: () => void;
    restore: Restore;
    siteName: string;
}) {
    const form = useForm({ confirmation: '' });
    const errors = form.errors as Record<string, string | undefined>;
    const confirmed = form.data.confirmation === siteName;

    function close() {
        form.reset();
        form.clearErrors();
        onClose();
    }

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        if (!confirmed || form.processing) return;
        form.post(`/restores/${restore.id}/switch`, { preserveScroll: true, onSuccess: close });
    }

    return (
        <Dialog
            open={open}
            onClose={close}
            locked={form.processing}
            title="Switch the site to this backup?"
            description={
                <>
                    Everything the app saved after <Time at={restore.backup_at} mode="datetime" /> (
                    <Time at={restore.backup_at} />) will be missing from the site.
                </>
            }
        >
            <form onSubmit={submit} noValidate className="flex flex-col gap-4">
                <ul className="flex list-disc flex-col gap-1.5 pl-4 text-[12.5px] leading-relaxed text-fg-2 marker:text-fg-subtle">
                    <li>The database of today stays under another name, and one press goes back.</li>
                    <li>The site loses its database for a few seconds.</li>
                    <li>
                        Jobs that waited in the database at the time of the backup run again, such as emails. People may
                        have to sign in again.
                    </li>
                    {restore.deploys_since > 0 && (
                        <li className="text-attention-fg">
                            The site was deployed{' '}
                            {restore.deploys_since === 1 ? 'once' : plural(restore.deploys_since, 'time')} since then.
                            Deploy it again after the switch, so its migrations run.
                        </li>
                    )}
                </ul>
                <Field label={`Type ${siteName} to confirm`} error={errors.confirmation}>
                    {({ id, describedBy, invalid }) => (
                        <TextInput
                            id={id}
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            data-autofocus
                            value={form.data.confirmation}
                            autoComplete="off"
                            autoCapitalize="none"
                            spellCheck={false}
                            disabled={form.processing}
                            onChange={(event) => form.setData('confirmation', event.target.value)}
                        />
                    )}
                </Field>
                <FormAlert messages={[errors.restore]} />
                <ActionBar cancel={close} busy={form.processing}>
                    <Button
                        type="submit"
                        variant="primary"
                        disabled={!confirmed}
                        loading={form.processing}
                        loadingText="Switching…"
                    >
                        Switch the site
                    </Button>
                </ActionBar>
            </form>
        </Dialog>
    );
}

function RemoveDialog({ open, onClose, restore }: { open: boolean; onClose: () => void; restore: Restore }) {
    const { busy, error, clear, visit } = useAsk();
    const live = restore.status === 'live';
    const size = live ? restore.live_bytes : restore.restored_bytes;

    function close() {
        clear();
        onClose();
    }

    return (
        <Dialog
            open={open}
            onClose={close}
            locked={busy}
            title={live ? 'Remove the old database?' : 'Remove the restored database?'}
            description={
                live
                    ? 'After this you can’t go back. What the app saved between the backup and the switch is only in there.'
                    : 'The site does not use it, and the backup stays where it is. Changes made in it are lost.'
            }
        >
            <p className="text-[12.5px] leading-relaxed text-fg-muted">
                Removing{' '}
                <code className="font-mono text-[11.5px] [overflow-wrap:anywhere] text-fg">
                    {live ? restore.kept_name : restore.restored_name}
                </code>
                {size === null ? ' frees its disk space.' : ` frees about ${formatBytes(size)} on the server.`}
            </p>
            <FormAlert messages={[error]} />
            <ActionBar cancel={close} busy={busy} focusCancel>
                <Button
                    variant="destructive"
                    loading={busy}
                    loadingText="Removing…"
                    onClick={() => router.delete(`/restores/${restore.id}`, visit(close))}
                >
                    Remove database
                </Button>
            </ActionBar>
        </Dialog>
    );
}

/** "Newest 100 of 360" for a list that does not hold everything. */
export function olderWords(shown: number, total: number): string {
    return `These are the newest ${formatNumber(shown)} of ${formatNumber(total)}.`;
}
