import { Time } from '@/components/Time';
import { cn } from '@/lib/cn';
import { formatBytes } from '@/lib/format';
import type { BackupDisk } from '@/types/models';

/** So much of the bar at least, or a small copy on a large disk would not be seen. */
const LEAST = 1.5;
/** What is missing gets this much of the width, so that the end of the disk stays easy to see. */
const LEAST_OVER = 8;
const MOST_OVER = 50;

/** Whether the last reading leaves room, or null when nobody can say. */
export function hasRoom(disk: BackupDisk | null, needed: number | null): boolean | null {
    return !disk || disk.old || needed === null ? null : disk.free >= needed;
}

/**
 * The disk of the server: what is used, what this restore takes, and what is left. With `back`, how
 * much space a removal gives back. Without a fresh reading it says so and draws nothing.
 */
export function RoomBar({
    disk,
    needed,
    back = false,
}: {
    disk: BackupDisk | null;
    needed: number | null;
    back?: boolean;
}) {
    if (!disk || disk.old || needed === null) {
        return (
            <p className="text-[12.5px] leading-relaxed text-fg-muted">
                {back ? (
                    needed === null ? (
                        'Its disk space comes back.'
                    ) : (
                        <>
                            About <b className="nums font-medium text-fg">{formatBytes(needed)}</b> comes back.
                        </>
                    )
                ) : disk ? (
                    <>
                        The last disk reading of {disk.server} is too old (<Time at={disk.read_at} />
                        ), so Sokmo can’t show how much room there is. The server looks before it begins.
                    </>
                ) : (
                    'A restore needs room for a second copy. The server looks before it begins.'
                )}
            </p>
        );
    }
    return (
        <figure className="flex flex-col gap-2">
            <figcaption className="flex flex-wrap items-baseline justify-between gap-x-3 text-[12px] text-fg-muted">
                <span className="[overflow-wrap:anywhere]">
                    Disk of <span className="font-medium text-fg">{disk.server}</span>, {formatBytes(disk.total)}
                </span>
                <Time at={disk.read_at} prefix="read " className="text-[11.5px] text-fg-subtle" />
            </figcaption>
            {back ? <Returned disk={disk} bytes={needed} /> : <Taken disk={disk} needed={needed} />}
        </figure>
    );
}

const percent = (part: number, whole: number) => Math.max(0, Math.min(100, (part / whole) * 100));

/** A removal gives back a part of what is used. */
function Returned({ disk: { total, free }, bytes }: { disk: BackupDisk; bytes: number }) {
    const width = Math.max(LEAST, percent(bytes, total));
    const used = Math.max(0, total - free - bytes);
    return (
        <>
            <div aria-hidden="true" className="cell-hollow flex h-3.5 gap-0.5 overflow-hidden rounded-[4px]">
                <i
                    className="block bg-cell-neutral"
                    style={{ width: `${Math.min(100 - width, percent(used, total))}%` }}
                />
                <i className="block bg-cell-ok" style={{ width: `${width}%` }} />
            </div>
            <ul className={legend}>
                <Part swatch="bg-cell-neutral" label="Used" bytes={used} />
                <Part swatch="bg-cell-ok" label="Comes back" bytes={bytes} />
                <Part swatch="cell-hollow" label="Free after that" bytes={free + bytes} />
            </ul>
        </>
    );
}

/** A restore takes a part of what is free. What it needs too much runs past the end of the disk. */
function Taken({ disk: { total, free }, needed }: { disk: BackupDisk; needed: number }) {
    const missing = Math.max(0, needed - free);
    const over = missing > 0 ? Math.min(MOST_OVER, Math.max(LEAST_OVER, percent(missing, total + missing))) : 0;
    const width = missing > 0 ? 0 : Math.max(LEAST, percent(needed, total));
    // A small copy on a full disk still shows, so the used part makes room for it.
    const used = Math.min(100 - Math.max(width, missing > 0 ? LEAST : 0), percent(total - free, total));
    return (
        <>
            <div aria-hidden="true" className={cn('flex', over > 0 && 'pt-0.5')}>
                <div className="cell-hollow relative h-4 rounded-[4px]" style={{ width: `${100 - over}%` }}>
                    <i
                        className="absolute inset-y-0 left-0 block rounded-l-[4px] bg-cell-neutral"
                        style={{ width: `${used}%` }}
                    />
                    <i
                        className={cn(
                            'absolute inset-y-1 block',
                            over > 0 ? 'bg-cell-bad' : 'rounded-r-[2px] bg-cell-info',
                        )}
                        style={{ left: `${used}%`, width: `${over > 0 ? 100 - used : width}%` }}
                    />
                    {over > 0 && <i className="absolute -inset-y-0.5 right-0 z-[1] block w-0.5 bg-fg" />}
                </div>
                {over > 0 && <i className="ui-short my-1 block flex-1 rounded-r-[2px]" />}
            </div>
            {over > 0 && (
                <p
                    aria-hidden="true"
                    className="-mt-1.5 text-right text-[11px] leading-4 text-fg-muted"
                    style={{ width: `${100 - over}%` }}
                >
                    end of the disk
                </p>
            )}
            <ul className={legend}>
                <Part swatch="bg-cell-neutral" label="Used" bytes={total - free} />
                <Part swatch="cell-hollow" label="Free now" bytes={free} />
                <Part
                    swatch={over > 0 ? 'bg-cell-bad' : 'bg-cell-info'}
                    label="Room it needs, with a reserve"
                    about
                    bytes={needed}
                />
                {over > 0 && <Part swatch="ui-short" label="Missing" bytes={missing} bad />}
            </ul>
        </>
    );
}

const legend = 'flex flex-wrap gap-x-4 gap-y-1 text-[12px] text-fg-muted';

function Part({
    swatch,
    label,
    bytes,
    about = false,
    bad = false,
}: {
    swatch: string;
    label: string;
    bytes: number;
    about?: boolean;
    bad?: boolean;
}) {
    return (
        <li className={cn('flex items-center gap-1.5', bad && 'text-danger-fg')}>
            <i aria-hidden="true" className={cn('block size-2.5 shrink-0 rounded-[2px]', swatch)} />
            <span>
                {label}{' '}
                <b className={cn('nums font-medium whitespace-nowrap', !bad && 'text-fg')}>
                    {about && 'about '}
                    {formatBytes(bytes)}
                </b>
            </span>
        </li>
    );
}
