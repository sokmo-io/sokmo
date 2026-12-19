import { cn } from '@/lib/cn';
import { formatWhen, timeAgo } from '@/lib/format';
import { actorIconFor } from '@/lib/status';
import type { DiaryEntry, DiaryMeta } from '@/types/models';

import { Icon } from './Icon';

function metaText(meta: DiaryMeta | null | undefined): string {
    if (!meta) {
        return '';
    }
    if (typeof meta === 'string') {
        return meta;
    }
    return Object.values(meta)
        .filter((value): value is string | number => typeof value === 'string' || typeof value === 'number')
        .join(' · ');
}

/** The activity feed, as GitHub's: who did what, newest first, on a thin timeline. */
export function DiaryList({ entries, className }: { entries: DiaryEntry[]; className?: string }) {
    return (
        <ol className={cn('flex flex-col', className)}>
            {entries.map((entry) => {
                const extra = metaText(entry.meta);
                return (
                    <li key={entry.id} className="group relative flex gap-3 pb-4 last:pb-0">
                        {/* The timeline's line, from this badge down to the next. */}
                        <span
                            aria-hidden="true"
                            className="absolute top-7 bottom-0 left-[13px] w-px bg-line-muted group-last:hidden"
                        />
                        <span className="relative grid size-7 shrink-0 place-items-center rounded-full border border-line bg-subtle text-fg-muted">
                            <Icon name={actorIconFor(entry.actor_type)} size={14} />
                        </span>
                        <div className="min-w-0 pt-1 text-sm leading-snug">
                            <p className="text-fg-muted [overflow-wrap:anywhere]">
                                <strong className="font-semibold text-fg">{entry.actor_name}</strong> {entry.text}
                            </p>
                            <p className="mt-0.5 text-xs break-words text-fg-muted">
                                <time dateTime={entry.time} title={formatWhen(entry.time)}>
                                    {timeAgo(entry.time)}
                                </time>
                                {extra && <span className="font-mono"> · {extra}</span>}
                            </p>
                        </div>
                    </li>
                );
            })}
        </ol>
    );
}
