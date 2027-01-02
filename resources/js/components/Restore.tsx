import { Link, router } from '@inertiajs/react';
import { useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { flushSync } from 'react-dom';

import { ActionBar } from '@/components/ActionBar';
import { CopyButton } from '@/components/Actions';
import { DatabasePicture, type DatabaseBox } from '@/components/backups/DatabasePicture';
import { MissingTime } from '@/components/backups/MissingTime';
import { RestoreHelpLink } from '@/components/backups/RestoreHelpLink';
import { hasRoom, RoomBar } from '@/components/backups/RoomBar';
import { StatusPill } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card, CardHeader, CardBody } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { FormAlert } from '@/components/FormAlert';
import { ChevronRight } from '@/components/icons';
import { sshCommand } from '@/components/Ident';
import { FixDialog } from '@/components/server/FixDialog';
import { StepChecklist, StepIcon, type ChecklistItem } from '@/components/Steps';
import { Time } from '@/components/Time';
import { cn } from '@/lib/cn';
import { exactBytes, formatBytes, formatClock, formatNumber, plural } from '@/lib/format';
import { lookFor, restoreStatus } from '@/lib/status';
import type { Backup, BackupDisk, Restore, RestoreLine, RestoreStatus, RestoreStep } from '@/types/models';

const moving: RestoreStatus[] = ['queued', 'restoring', 'switching', 'returning', 'removing'];
const over: RestoreStatus[] = ['failed', 'stopped', 'removed'];
const wide = 'w-[min(560px,calc(100vw-2rem))]';

/** A server works for it, so the page keeps asking. */
export const restoreMoving = (restore: Restore | null) => restore !== null && moving.includes(restore.status);

/** There is a second database, or one is on its way. The site can have only one. */
export const restoreOpen = (restore: Restore | null) =>
    restore !== null && !restore.finished_at && !over.includes(restore.status);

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

interface RestoreStartProps {
    backup: Backup | null;
    disk: BackupDisk | null;
    /** Shows the older copies of the site. Left out when there is none. */
    onOlder?: () => void;
    /** Opens the steps for a restore without Sokmo. */
    onHand?: (backup: Backup) => void;
    recovery?: Restore | null;
    onClose: () => void;
}

const recoverLabel = 'Restore into a new database';

function startWords(silent: string | null, recovery?: Restore | null) {
    if (recovery) {
        return {
            title: `${recoverLabel}?`,
            description: 'The site will use the new database only after you switch.',
        };
    }
    return silent
        ? {
              title: `${silent} does not answer`,
              description: 'Sokmo can’t restore this backup while the server is away. Nothing has changed.',
          }
        : {
              title: 'Restore this backup?',
              description: 'It goes into a new database first. The site keeps its own until you switch.',
          };
}

/** Nothing starts before the person has seen where the copy goes, and whether there is room for it. */
export function RestoreStartDialog({ backup, disk, onOlder, onHand, onClose, recovery }: RestoreStartProps) {
    const shown = useShown(backup);
    const { busy, error, clear, visit } = useAsk();
    /** The person wants to try a server that did not answer. */
    const [anyway, setAnyway] = useState(false);
    const silent = anyway ? null : (shown?.silent_server ?? null);
    const tight = hasRoom(disk, shown?.room_needed ?? null) === false;

    function close() {
        clear();
        setAnyway(false);
        onClose();
    }

    return (
        <Dialog
            open={backup !== null || Boolean(recovery)}
            onClose={close}
            locked={busy}
            className={wide}
            {...startWords(silent, recovery)}
            guide={!silent && 'restore'}
        >
            {recovery && (
                <p className="text-[13px] leading-relaxed text-fg">
                    The backup holds data up to <Time at={recovery.backup_at} mode="near" />.
                </p>
            )}
            {silent && <SilentServer onAnyway={() => setAnyway(true)} />}
            {shown && !silent && (
                <WhatHappens
                    backup={shown}
                    disk={disk}
                    tight={tight}
                    busy={busy}
                    onOlder={
                        onOlder &&
                        (() => {
                            // The dialog gives focus back when it closes, so the list takes it after that.
                            flushSync(close);
                            onOlder();
                        })
                    }
                />
            )}
            <FormAlert messages={[error]} />
            {silent ? (
                <ActionBar cancel={close} focusCancel>
                    <Button variant="default" onClick={() => shown && onHand?.(shown)}>
                        By hand
                    </Button>
                    <Button variant="primary" href="/sites/create">
                        Create a new site
                    </Button>
                </ActionBar>
            ) : (
                <ActionBar cancel={close} busy={busy} focusCancel={tight}>
                    <Button
                        variant={tight ? 'default' : 'primary'}
                        data-autofocus={!tight || undefined}
                        // The button that had the focus is gone.
                        autoFocus={anyway && !tight}
                        loading={busy}
                        loadingText="Starting"
                        onClick={() => {
                            const id = recovery?.backup_id ?? backup?.id;
                            if (!id) return;
                            const data = recovery ? { recover: recovery.id } : {};
                            router.post(`/backups/${id}/restore`, data, visit(close));
                        }}
                    >
                        {recovery ? recoverLabel : tight ? 'Try anyway' : 'Restore'}
                    </Button>
                </ActionBar>
            )}
        </Dialog>
    );
}

/** Up to when the copy holds data, where it goes, and the room that it takes. */
function WhatHappens({
    backup,
    disk,
    tight,
    busy,
    onOlder,
}: {
    backup: Backup;
    disk: BackupDisk | null;
    tight: boolean;
    busy: boolean;
    onOlder?: () => void;
}) {
    return (
        <>
            <p className="text-[13px] leading-relaxed text-fg">
                It holds the data up to{' '}
                <b className="font-semibold">
                    <Time at={backup.started_at ?? backup.created_at} mode="near" />
                </b>
                .
                {onOlder && (
                    <>
                        {' '}
                        Lost it earlier?{' '}
                        <button
                            type="button"
                            disabled={busy}
                            className="tap-compact text-accent-fg hover:underline"
                            onClick={onOlder}
                        >
                            Choose an older copy
                        </button>
                    </>
                )}
            </p>
            <DatabasePicture
                label={`${backup.site_name} keeps its database. A new one appears beside it.`}
                site={backup.site_name}
                used={0}
                boxes={[
                    { title: 'Its data of today', name: backup.database },
                    {
                        title: 'New, from the backup',
                        look: 'new',
                        facts: backup.bytes !== null && (
                            <span title={exactBytes(backup.bytes)}>{formatBytes(backup.bytes)} to read</span>
                        ),
                    },
                ]}
            />
            <RoomBar disk={disk} needed={backup.room_needed} />
            {tight && (
                <p role="alert" className="text-[12.5px] leading-relaxed text-danger-fg">
                    There is not enough room, so the server will most likely refuse. Free some space first.
                </p>
            )}
        </>
    );
}

/** Said before a restore that would only end with "Could not connect". */
function SilentServer({ onAnyway }: { onAnyway: () => void }) {
    return (
        <div className="flex flex-col gap-2 text-[13px] leading-relaxed text-fg">
            <p>
                <b className="font-semibold">If the server comes back,</b> restore the backup then.
            </p>
            <p>
                <b className="font-semibold">If it is lost,</b> create a new site on another server. Then open this
                backup again and choose <b className="font-semibold">By hand</b>: it shows each step.
            </p>
            <p className="text-[12.5px] text-fg-muted">
                Does it answer again?{' '}
                <button type="button" className="tap-compact text-accent-fg hover:underline" onClick={onAnyway}>
                    Try to restore
                </button>
            </p>
        </div>
    );
}

export function RestoreCard({
    restore,
    siteId,
    siteName,
    disk,
    canManage,
    retryBlocked,
}: {
    restore: Restore;
    siteId: string;
    siteName: string;
    disk: BackupDisk | null;
    canManage: boolean;
    retryBlocked?: string;
}) {
    const [asking, setAsking] = useState<'switch' | 'back' | null>(null);
    /** The restore as it was when a person asked to remove its copy. */
    const [removing, setRemoving] = useState<Restore | null>(null);
    const { busy, error, visit } = useAsk();
    const look = restore.unsure
        ? ({ tone: 'warn', label: 'Not known' } as const)
        : lookFor(restoreStatus, restore.status);
    const { status } = restore;
    const finishedRecovery = status === 'live' && restore.without_previous;
    const path = `/restores/${restore.id}`;
    // The reason stands above the output, so it is not in there again.
    const lines = restore.log.filter(({ text }, index) => index < restore.log.length - 1 || text !== restore.error);

    return (
        <Card as="section" aria-labelledby="restore-title">
            <CardHeader
                id="restore-title"
                icon="rollback"
                title="Restore"
                description={<Time at={restore.backup_at} mode="near" prefix="Backup of " focusable />}
                actions={<StatusPill tone={look.tone}>{look.label}</StatusPill>}
            />
            <CardBody className="flex flex-col gap-3.5">
                <p className="text-[13px] leading-relaxed text-fg" role="status">
                    {sentence(restore)}
                </p>
                {!over.includes(status) && !restore.without_previous && (
                    <Databases restore={restore} siteId={siteId} siteName={siteName} />
                )}
                {status === 'ready' && restore.deploy_again && (
                    <p
                        role="alert"
                        className="rounded-lg border border-attention-line bg-attention-muted p-3 text-[12.5px] leading-relaxed text-fg-2"
                    >
                        <b className="font-medium text-attention-fg">
                            The live release ran its migrations only in the restored database.
                        </b>{' '}
                        Deploy the site again, so they run here too.
                    </p>
                )}
                {status === 'ready' && <Complete restore={restore} />}
                <Steps restore={restore} />
                {restore.error && (
                    <p
                        className={cn(
                            'text-[12.5px] leading-normal [overflow-wrap:anywhere]',
                            moving.includes(status) || status === 'stopped' ? 'text-attention-fg' : 'text-danger-fg',
                        )}
                    >
                        {restore.error}
                        <RestoreHelpLink help={restore.help} />
                    </p>
                )}
                {lines.length > 0 && (
                    <Output lines={lines} live={moving.includes(status)} open={moving.includes(status)} />
                )}
                <FormAlert messages={[error]} />
                {canManage && !finishedRecovery ? (
                    <ActionBar className="flex-wrap">
                        {(status === 'queued' || status === 'restoring') && (
                            <Button
                                variant="default"
                                loading={busy}
                                loadingText="Stopping"
                                onClick={() => router.delete(`${path}/run`, visit())}
                            >
                                Stop
                            </Button>
                        )}
                        {status === 'ready' && (
                            <>
                                <Button variant="default" aria-haspopup="dialog" onClick={() => setRemoving(restore)}>
                                    Remove
                                </Button>
                                {!restore.unsure && (
                                    <Button
                                        variant="primary"
                                        aria-haspopup="dialog"
                                        onClick={() => setAsking('switch')}
                                    >
                                        Switch the site
                                    </Button>
                                )}
                            </>
                        )}
                        {status === 'live' && (
                            <>
                                <Button variant="default" aria-haspopup="dialog" onClick={() => setRemoving(restore)}>
                                    Remove the old one
                                </Button>
                                <Button variant="default" aria-haspopup="dialog" onClick={() => setAsking('back')}>
                                    Go back to the old data
                                </Button>
                            </>
                        )}
                        <Retry restore={restore} blocked={retryBlocked} />
                    </ActionBar>
                ) : (
                    restoreOpen(restore) && (
                        <p className="text-[12px] text-fg-muted">Only an owner or admin can go on with it.</p>
                    )
                )}
            </CardBody>
            <SwitchDialog
                open={asking === 'switch'}
                onClose={() => setAsking(null)}
                restore={restore}
                siteName={siteName}
            />
            <GoBackDialog
                open={asking === 'back'}
                onClose={() => setAsking(null)}
                restore={restore}
                siteName={siteName}
            />
            <RemoveDialog
                asked={removing}
                now={restore}
                onClose={() => setRemoving(null)}
                siteName={siteName}
                disk={disk}
            />
        </Card>
    );
}

function Retry({ restore, blocked }: { restore: Restore; blocked?: string }) {
    const [asking, setAsking] = useState<'agent' | 'recover' | null>(null);
    const { busy, error, visit } = useAsk();
    if (!over.includes(restore.status) || !restore.backup_id) return null;
    const agent = restore.update_agent;
    return (
        <>
            <FormAlert messages={[error]} />
            {agent && (
                <>
                    <Button variant="primary" aria-haspopup="dialog" onClick={() => setAsking('agent')}>
                        Update the agent
                    </Button>
                    <FixDialog
                        kind={asking === 'agent' ? 'agent' : null}
                        onClose={() => setAsking(null)}
                        server={agent.name}
                        ssh={sshCommand(agent.ip, agent.port)}
                        sites={[]}
                        updates={agent.updates}
                    />
                </>
            )}
            <Button
                variant={restore.can_recover ? 'primary' : 'default'}
                aria-haspopup={restore.can_recover ? 'dialog' : undefined}
                loading={busy}
                loadingText="Starting"
                disabled={Boolean(blocked)}
                title={blocked}
                onClick={() => {
                    if (restore.can_recover) setAsking('recover');
                    else router.post(`/backups/${restore.backup_id}/restore`, {}, visit());
                }}
            >
                {restore.can_recover ? recoverLabel : 'Try again'}
            </Button>
            <RestoreStartDialog
                backup={null}
                disk={null}
                recovery={asking === 'recover' && restore.can_recover ? restore : null}
                onClose={() => setAsking(null)}
            />
        </>
    );
}

/** Nobody knows which of the two databases the site uses. */
const isLost = (restore: Restore) =>
    restore.unsure && (restore.status === 'switching' || restore.status === 'returning');

function sentence(restore: Restore): ReactNode {
    if (isLost(restore)) {
        return 'Sokmo starts no new deploy until it knows which database is live. Check PostgreSQL and the connection to the server, then wait for Sokmo to confirm the switch result.';
    }
    if (restore.unsure && restore.status === 'restoring') {
        if (restore.without_previous) return 'Sokmo keeps asking the server how the restore ended.';
        return 'Sokmo keeps asking the server how the restore ended. The site keeps using its own database.';
    }
    if (restore.unsure && restore.status === 'ready') {
        return 'Sokmo does not know whether the restored database is whole, so the site can’t switch to it. Remove it and restore the backup again.';
    }
    if (restore.without_previous) return recoverySentence(restore);
    switch (restore.status) {
        case 'queued':
            return 'Waiting to start. Another job on the server can go first.';
        case 'restoring':
            return 'The server fills a new database. The site keeps using its own.';
        case 'ready':
            return restore.deploy_again
                ? 'The site uses its own database again. The restored one is still beside it.'
                : 'The backup is restored beside the site’s database. Nothing has changed for the site.';
        case 'switching':
            return 'The two databases change places. The site loses its database for a few seconds.';
        case 'returning':
            return 'The site gets its own database back. It loses its database for a few seconds.';
        case 'live':
            return 'The site uses the restored database. Look at the site, then remove the old one or go back to the old data.';
        case 'removing':
            return 'The server removes the database that the site does not use.';
        default:
            return 'The restore did not finish. The site was not touched, and the server kept nothing of it.';
    }
}

function recoverySentence(restore: Restore): ReactNode {
    switch (restore.status) {
        case 'queued':
            return 'Waiting to restore the backup into a new database.';
        case 'restoring':
            return 'The server is restoring the backup into a new database.';
        case 'ready':
            return (
                <>
                    The backup is in <b className="break-all">{restore.restored_name}</b>. Switch when you want the site
                    to use it.
                </>
            );
        case 'switching':
            return 'The server is giving the restored database the name the site uses.';
        case 'live':
            return 'The site uses the restored database. The old database is gone.';
        case 'removing':
            return 'The server is removing the restored database.';
    }
}

const isLive = (restore: Restore) =>
    restore.status === 'live' || (restore.kept_name !== null && restore.switched_at !== null);

const sizeOf = (bytes: number | null): ReactNode =>
    bytes !== null && <span title={exactBytes(bytes)}>{formatBytes(bytes)}</span>;

/** Whether every table of the site is in the restored database, before the site moves to it. */
function Complete({ restore: { tables, live_tables, deploys } }: { restore: Restore }) {
    if (tables === null) return null;
    if (live_tables === null) {
        return <p className="text-[12.5px] leading-relaxed text-fg-2">It has {plural(tables, 'table')}.</p>;
    }
    if (tables === live_tables) {
        return (
            <p className="flex items-start gap-2 text-[12.5px] leading-relaxed text-fg-2">
                <StepIcon state="ok" className="mt-[3px]" />
                {tables === 1 ? 'Its one table is there.' : `All ${formatNumber(tables)} tables are there.`}
            </p>
        );
    }
    return (
        <p
            role="alert"
            className="rounded-lg border border-attention-line bg-attention-muted p-3 text-[12.5px] leading-relaxed text-fg-2"
        >
            <b className="font-medium text-attention-fg">
                It has {plural(tables, 'table')}, but the site’s own database has {formatNumber(live_tables)}.
            </b>{' '}
            {deploys.length > 0
                ? `There ${deploys.length === 1 ? 'was' : 'were'} ${plural(deploys.length, 'deploy')} since the backup, which can be the reason.`
                : 'Find out why before you switch.'}
        </p>
    );
}

/** The one that the site uses has another name than this, and nobody knows which one that is. */
function lostBoxes({ restored_name, kept_name }: Restore): [DatabaseBox, DatabaseBox] {
    const facts = 'its name while the site uses the other one';
    return [
        { title: 'Its own data', name: kept_name, facts },
        { title: 'From the backup', name: restored_name, facts },
    ];
}

/** The two databases of the site: its own first, then the one from the backup. */
function boxesOf(restore: Restore): [DatabaseBox, DatabaseBox] {
    const live = isLive(restore);
    const made = restore.tables !== null;
    return [
        {
            title: live ? (
                <>
                    Its data until <Time at={restore.switched_at} mode="near" />
                </>
            ) : (
                'Its data of today'
            ),
            name: live ? restore.kept_name : restore.database,
            facts: sizeOf(restore.live_bytes),
        },
        {
            title: (
                <>
                    From the backup of <Time at={restore.backup_at} mode="near" />
                </>
            ),
            name: live ? restore.database : restore.restored_name,
            tag: restore.can_preview && (
                <CopyButton
                    size="sm"
                    label="Copy name"
                    aria-label="Copy restored database name"
                    value={restore.restored_name}
                />
            ),
            look: made ? undefined : 'new',
            facts: made && sizeOf(restore.restored_bytes),
        },
    ];
}

/** Which database the site uses now. The mark moves when a switch has happened. */
function Databases({ restore, siteId, siteName }: { restore: Restore; siteId: string; siteName: string }) {
    const live = isLive(restore);
    if (isLost(restore)) {
        return (
            <DatabasePicture
                label={`Sokmo does not know which of the two databases ${siteName} uses.`}
                site={siteName}
                boxes={lostBoxes(restore)}
            />
        );
    }
    return (
        <>
            <DatabasePicture
                label={live ? `${siteName} uses the restored database.` : `${siteName} uses its own database.`}
                site={siteName}
                boxes={boxesOf(restore)}
                used={live ? 1 : 0}
                broken={restore.status === 'switching' || restore.status === 'returning'}
            />
            {restore.can_preview && (
                <p className="text-[12.5px] leading-relaxed text-fg-2">
                    To look before you switch, take a personal login from{' '}
                    <Link
                        className="tap-compact text-fg underline underline-offset-3"
                        href={`/sites/${siteId}/database`}
                    >
                        Database
                    </Link>{' '}
                    and open the restored database in your database app with the copied name.
                </p>
            )}
        </>
    );
}

const work: Array<{ step: RestoreStep; label: string }> = [
    { step: 'check', label: 'Open the backup, look for room' },
    { step: 'read', label: 'Read the data' },
    { step: 'index', label: 'Build the indexes' },
    { step: 'count', label: 'Count every table' },
];

/** The parts of a restore with the time each took. The panel looks every few seconds, so a short one has none. */
function stepsOf(restore: Restore): ChecklistItem[] {
    const { log, status } = restore;
    const places = work.map(({ step }) => log.findIndex((line) => line.step === step));
    const newest = Math.max(...places);
    const made = restore.tables !== null;
    return work.map(({ step, label }, index) => {
        const place = places[index];
        const line = log[place];
        const passed = made || places.slice(index + 1).some((later) => later >= 0);
        const current = !passed && (place >= 0 ? place === newest : newest < 0 && index === 0);
        const after = log[place + 1];
        const now = {
            restoring: restore.unsure ? 'pending' : 'running',
            failed: 'failed',
            stopped: 'skipped',
        } as const;
        const state = passed ? 'ok' : current && status in now ? now[status as keyof typeof now] : 'pending';
        return {
            key: step,
            label,
            state,
            started_at: line?.at,
            duration_ms:
                line && after && state !== 'running' && state !== 'pending'
                    ? Date.parse(after.at) - Date.parse(line.at)
                    : null,
            detail:
                step === 'read' && state === 'running' && restore.bytes !== null
                    ? `${formatBytes(Math.min(restore.bytes, restore.backup_bytes))} of ${formatBytes(restore.backup_bytes)}`
                    : undefined,
        };
    });
}

function Steps({ restore }: { restore: Restore }) {
    const { status, bytes, backup_bytes } = restore;
    if (!['queued', 'restoring', 'failed', 'stopped'].includes(status)) return null;
    // A job that never began has no steps to look back at.
    if (over.includes(status) && !restore.log.some((line) => line.step)) return null;
    const steps = stepsOf(restore);
    const reading = steps.some((step) => step.key === 'read' && step.state === 'running');
    const part = reading && backup_bytes > 0 ? Math.min(1, (bytes ?? 0) / backup_bytes) : 0;
    return (
        <div className="overflow-hidden rounded-md border border-line">
            {reading && (
                <div
                    role="progressbar"
                    aria-label="Backup read"
                    aria-valuemin={0}
                    aria-valuemax={100}
                    aria-valuenow={Math.round(part * 100)}
                    className="h-1 bg-line-strong/50"
                >
                    <div
                        className="ui-stripes h-full w-full origin-left transition-transform duration-300 ease-out motion-reduce:transition-none"
                        style={{ transform: `scaleX(${part})` }}
                    />
                </div>
            )}
            <StepChecklist items={steps} className="py-1" />
        </div>
    );
}

const lineTone: Record<RestoreLine['tone'], string> = {
    step: 'text-code-fg',
    good: 'text-success-fg',
    bad: 'text-danger-fg',
};

/** What happened, line by line. It is open while the server works, and folds away after that. */
function Output({ lines, live, open: begin }: { lines: RestoreLine[]; live: boolean; open: boolean }) {
    const box = useRef<HTMLOListElement>(null);
    const [open, setOpen] = useState(begin);
    const [before, setBefore] = useState(begin);
    if (begin !== before) {
        setBefore(begin);
        setOpen(begin);
    }
    useLayoutEffect(() => {
        if (box.current) box.current.scrollTop = box.current.scrollHeight;
    }, [lines.length, open]);
    return (
        <details open={open} onToggle={(event) => setOpen(event.currentTarget.open)} className="group">
            <summary className="inline-flex min-h-7 cursor-pointer list-none items-center gap-1.5 rounded-md px-1.5 text-xs font-medium text-fg-muted hover:bg-hover hover:text-fg [&::-webkit-details-marker]:hidden">
                <ChevronRight size={12} aria-hidden="true" className="ui-chevron shrink-0 group-open:rotate-90" />
                Output
                <span className="nums font-normal text-fg-subtle">({plural(lines.length, 'line')})</span>
            </summary>
            <ol
                ref={box}
                tabIndex={0}
                aria-label="Output"
                className="mt-1.5 max-h-48 overflow-auto overscroll-contain rounded-md bg-code px-3 py-2.5 font-mono text-xs leading-relaxed"
            >
                {lines.map((line, index) => {
                    const now = live && index === lines.length - 1 && line.tone === 'step';
                    return (
                        <li key={index} className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-3">
                            <time dateTime={line.at} className="nums text-code-muted">
                                {formatClock(line.at)}
                            </time>
                            <span
                                className={cn('[overflow-wrap:anywhere]', now ? 'text-info-fg' : lineTone[line.tone])}
                            >
                                {line.text}
                                {now && '…'}
                            </span>
                        </li>
                    );
                })}
            </ol>
        </details>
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
    const { busy, error, clear, visit } = useAsk();

    function close() {
        clear();
        onClose();
    }

    return (
        <Dialog open={open} onClose={close} locked={busy} className={wide} title="Switch the site to this backup?">
            <MissingTime
                from={restore.backup_at}
                fromLabel="Backup"
                deploys={restore.deploys}
                holder="the backup"
                what={
                    restore.without_previous
                        ? 'is not in this backup. There is no way back after this switch.'
                        : 'will be missing from the site. It stays in the old database, so you can go back.'
                }
            />
            {!restore.without_previous && (
                <DatabasePicture
                    label={`${siteName} uses its own database now, and the restored one after the switch.`}
                    site={siteName}
                    boxes={asked(
                        restore,
                        1,
                        <StatusPill tone="info" pulse={false}>
                            After the switch
                        </StatusPill>,
                    )}
                    used={0}
                    next={1}
                />
            )}
            <Points deployed={restore.deploys.length > 0}>
                {restore.without_previous ? (
                    <li>The restored database takes the name the app already uses.</li>
                ) : (
                    <>
                        <li>
                            The restored database takes the name of the current one, so the app needs no new setting.
                        </li>
                        <li>The site has no database for a few seconds.</li>
                    </>
                )}
                <li>Jobs that waited in the database at backup time can run again.</li>
                {restore.has_redis && (
                    <li>
                        The restore leaves Redis unchanged. Its cache can hold old answers and its queue can hold jobs
                        for data that is gone.
                    </li>
                )}
            </Points>
            <FormAlert messages={[error]} />
            <ActionBar cancel={close} busy={busy}>
                <Button
                    variant="primary"
                    loading={busy}
                    loadingText="Switching"
                    onClick={() => router.post(`/restores/${restore.id}/switch`, {}, visit(close))}
                >
                    Switch the site
                </Button>
            </ActionBar>
        </Dialog>
    );
}

/** What to know before the databases change places. The one that the site gets has not seen the later deploys. */
function Points({ deployed, children }: { deployed: boolean; children: ReactNode }) {
    return (
        <ul className="flex list-disc flex-col gap-1 pl-4 text-[12.5px] leading-relaxed text-fg-2 marker:text-fg-subtle">
            {children}
            {deployed && (
                <li className="text-attention-fg">Deploy the site again after that, so its migrations run.</li>
            )}
        </ul>
    );
}

/** The boxes of a dialog. The times and numbers stay on the card, so that the tags have room. */
function asked(restore: Restore, place: 0 | 1, tag: ReactNode, look?: 'going'): [DatabaseBox, DatabaseBox] {
    const titles = [isLive(restore) ? 'Its old data' : 'Its data of today', 'From the backup'];
    return boxesOf(restore).map(({ name }, index) => ({
        title: titles[index],
        name,
        ...(index === place && { tag, look }),
    })) as [DatabaseBox, DatabaseBox];
}

function GoBackDialog({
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
    const { busy, error, clear, visit } = useAsk();
    const { switched_at } = restore;
    // The list begins at the backup.
    const deploys = restore.deploys.filter((at) => switched_at && Date.parse(at) > Date.parse(switched_at));

    function close() {
        clear();
        onClose();
    }

    return (
        <Dialog open={open} onClose={close} locked={busy} className={wide} title="Go back to the old data?">
            {switched_at && (
                <MissingTime
                    from={switched_at}
                    fromLabel="Switch"
                    deploys={deploys}
                    holder="the old data"
                    what="will be missing from the site. It stays in the restored database."
                />
            )}
            <DatabasePicture
                label={`${siteName} uses the restored database now, and its own one after this.`}
                site={siteName}
                boxes={asked(
                    restore,
                    0,
                    <StatusPill tone="info" pulse={false}>
                        After going back
                    </StatusPill>,
                )}
                used={1}
                next={0}
            />
            <Points deployed={deploys.length > 0}>
                <li>The site has no database for a few seconds.</li>
            </Points>
            <FormAlert messages={[error]} />
            <ActionBar cancel={close} busy={busy}>
                <Button
                    variant="primary"
                    loading={busy}
                    loadingText="Going back"
                    onClick={() => router.delete(`/restores/${restore.id}/switch`, visit(close))}
                >
                    Go back to the old data
                </Button>
            </ActionBar>
        </Dialog>
    );
}

/** It stays as it was when it opened, and removes only the database that it shows. */
function RemoveDialog({
    asked: seen,
    now,
    onClose,
    siteName,
    disk,
}: {
    asked: Restore | null;
    now: Restore;
    onClose: () => void;
    siteName: string;
    disk: BackupDisk | null;
}) {
    const { busy, error, clear, visit } = useAsk();
    const restore = useShown(seen) ?? now;
    const live = isLive(restore);
    const moved = seen !== null && !busy && (now.id !== seen.id || now.status !== seen.status);
    const boxes = asked(restore, live ? 0 : 1, <StatusPill tone="bad">Goes away</StatusPill>, 'going');

    function close() {
        clear();
        onClose();
    }

    return (
        <Dialog
            open={seen !== null}
            onClose={close}
            locked={busy}
            className={wide}
            title={live ? 'Remove the old database?' : 'Remove the restored database?'}
            description={
                live
                    ? 'After this you can’t go back. What the app saved between the backup and the switch is only in there.'
                    : 'The backup stays where it is. Changes made in this database are lost.'
            }
        >
            {restore.without_previous ? (
                <p className="break-all text-[13px] text-fg">{restore.restored_name}</p>
            ) : (
                <DatabasePicture
                    label={`${siteName} keeps the database it uses. The other one goes away.`}
                    site={siteName}
                    boxes={boxes}
                    used={live ? 1 : 0}
                />
            )}
            <RoomBar disk={disk} needed={live ? restore.live_bytes : restore.restored_bytes} back />
            <FormAlert messages={[moved ? 'This restore has moved on. Look at the page again.' : error]} />
            <ActionBar cancel={close} busy={busy} focusCancel>
                <Button
                    variant="destructive"
                    disabled={moved}
                    loading={busy}
                    loadingText="Removing"
                    onClick={() =>
                        router.delete(`/restores/${restore.id}`, {
                            data: { database: boxes[live ? 0 : 1].name },
                            ...visit(close),
                        })
                    }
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
