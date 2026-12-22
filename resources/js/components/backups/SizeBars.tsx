import { sizeChange, FEW_NIGHTS } from '@/lib/backups';
import { cn } from '@/lib/cn';
import { formatBytes, formatDateTime } from '@/lib/format';
import type { Backup } from '@/types/models';

/** The size of a copy beside the good ones before it, on one scale. The last bar is this copy. */
export function SizeBars({ copies }: { copies: Backup[] }) {
    if (copies.length < 2) return null;
    const now = copies[copies.length - 1];
    const before = copies[copies.length - 2];
    const most = Math.max(...copies.map((copy) => copy.bytes ?? 0), 1);
    return (
        <figure className="flex flex-col gap-2">
            <figcaption className="text-[12.5px] leading-relaxed text-fg-2">
                <span className="nums font-medium text-fg">{formatBytes(now.bytes)}</span>,{' '}
                {sizeChange(now.bytes ?? 0, before.bytes ?? 0)}
            </figcaption>
            {copies.length >= FEW_NIGHTS && (
                <div className="flex items-end gap-3">
                    <ol
                        aria-label="Size of this copy and of those before it"
                        className="flex h-12 min-w-0 flex-1 items-end gap-1 border-b border-line"
                    >
                        {copies.map((copy, index) => (
                            <li
                                key={copy.id}
                                title={`${formatDateTime(copy.started_at ?? copy.created_at)}, ${formatBytes(copy.bytes)}`}
                                className="flex h-full min-w-0 flex-1 items-end"
                            >
                                <span className="sr-only">
                                    {formatDateTime(copy.started_at ?? copy.created_at)}, {formatBytes(copy.bytes)}
                                </span>
                                <i
                                    aria-hidden="true"
                                    className={cn(
                                        'mx-auto block w-full max-w-5 rounded-t-[3px]',
                                        index === copies.length - 1 ? 'bg-cell-ok' : 'bg-cell-neutral/60',
                                    )}
                                    style={{ height: `${Math.max(4, ((copy.bytes ?? 0) / most) * 100)}%` }}
                                />
                            </li>
                        ))}
                    </ol>
                    <span className="num shrink-0 self-start font-mono text-[10.5px] text-fg-subtle">
                        up to {formatBytes(most)}
                    </span>
                </div>
            )}
        </figure>
    );
}
