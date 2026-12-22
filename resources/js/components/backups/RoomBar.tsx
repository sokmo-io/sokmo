import { Time } from '@/components/Time';
import { cn } from '@/lib/cn';
import { formatBytes } from '@/lib/format';
import type { BackupDisk } from '@/types/models';

/** So much of the bar at least, or a small copy on a large disk would not be seen. */
const LEAST = 1.5;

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
    const { total, free } = disk;
    const used = back ? total - free - needed : total - free;
    const missing = back ? 0 : Math.max(0, needed - free);
    const share = (bytes: number) => Math.max(0, Math.min(100, (bytes / total) * 100));
    const middle = Math.max(LEAST, share(Math.min(needed, back ? needed : free)));
    const parts = [
        { key: 'used', label: 'Used', bytes: Math.max(0, used), swatch: 'bg-cell-neutral' },
        back
            ? { key: 'back', label: 'Comes back', bytes: needed, swatch: 'bg-cell-ok' }
            : {
                  key: 'needed',
                  label: 'Needed for the copy',
                  bytes: needed,
                  swatch: missing > 0 ? 'bg-cell-bad' : 'bg-cell-info',
              },
        missing > 0
            ? { key: 'missing', label: 'Missing', bytes: missing, swatch: null }
            : {
                  key: 'free',
                  label: 'Free after that',
                  bytes: back ? free + needed : free - needed,
                  swatch: 'cell-hollow',
              },
    ];
    return (
        <figure className="flex flex-col gap-2">
            <figcaption className="flex flex-wrap items-baseline justify-between gap-x-3 text-[12px] text-fg-muted">
                <span className="[overflow-wrap:anywhere]">
                    Disk of <span className="font-medium text-fg">{disk.server}</span>, {formatBytes(total)}
                </span>
                <Time at={disk.read_at} prefix="read " className="text-[11.5px] text-fg-subtle" />
            </figcaption>
            <div aria-hidden="true" className="cell-hollow flex h-3.5 gap-0.5 overflow-hidden rounded-[4px]">
                <i className="block bg-cell-neutral" style={{ width: `${Math.min(100 - middle, share(used))}%` }} />
                <i className={cn('block', parts[1].swatch)} style={{ width: `${middle}%` }} />
            </div>
            <ul className="flex flex-wrap gap-x-4 gap-y-1 text-[12px] text-fg-muted">
                {parts.map((part) => (
                    <li
                        key={part.key}
                        className={cn('flex items-center gap-1.5', part.key === 'missing' && 'text-danger-fg')}
                    >
                        {part.swatch && (
                            <i aria-hidden="true" className={cn('block size-2.5 rounded-[2px]', part.swatch)} />
                        )}
                        {part.label}
                        <b className={cn('nums font-medium', part.key !== 'missing' && 'text-fg')}>
                            {part.key === 'needed' && 'about '}
                            {formatBytes(part.bytes)}
                        </b>
                    </li>
                ))}
            </ul>
        </figure>
    );
}
