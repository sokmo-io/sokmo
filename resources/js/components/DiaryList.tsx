import { Link } from '@inertiajs/react';
import { Fragment, type ReactNode } from 'react';

import { useNewIds } from '@/hooks/useChanges';
import { cn } from '@/lib/cn';
import { actorIconFor, type IconName } from '@/lib/status';
import type { DiaryEntry, DiaryMeta } from '@/types/models';

import { Icon } from './Icon';
import { Time } from './Time';

function metaText(meta: DiaryMeta | null | undefined): string {
    if (!meta) {
        return '';
    }
    if (typeof meta === 'string') {
        return meta;
    }
    // Ids (deployment_id, server_id ...) mean nothing to a reader.
    return Object.entries(meta)
        .filter(([key]) => key !== 'id' && !key.endsWith('_id'))
        .map(([, value]) => value)
        .filter((value): value is string | number => typeof value === 'string' || typeof value === 'number')
        .map((value) => (typeof value === 'string' && /^[0-9a-f]{40}$/.test(value) ? value.slice(0, 7) : value))
        .join(' · ');
}

// A host, a server name or a SHA: anything with a dot or a dash between word characters.
const IDENT = /([\w-]+(?:[.-][\w-]+)+[.,;:]?)/g;

/** Keeps identifiers in a sentence ("sg-prod-2", "shop.example.com") together when they fit. */
export function noBreakIdents(text: string): ReactNode {
    const parts = text.split(IDENT);
    if (parts.length === 1) {
        return text;
    }
    return parts.map((part, index) =>
        index % 2 === 1 ? (
            <span key={index} className="inline-block max-w-full align-bottom [overflow-wrap:anywhere]">
                {part}
            </span>
        ) : (
            <Fragment key={index}>{part}</Fragment>
        ),
    );
}

type ChipTone = 'ok' | 'warn' | 'bad' | 'info' | 'brand' | 'neutral';

const chipClass: Record<ChipTone, string> = {
    ok: 'border-transparent bg-success-muted text-success-fg',
    warn: 'border-transparent bg-attention-muted text-attention-fg',
    bad: 'border-transparent bg-danger-muted text-danger-fg',
    info: 'border-transparent bg-info-muted text-info-fg',
    brand: 'border-transparent bg-accent-muted text-accent-fg',
    neutral: 'border-line bg-raised text-fg-2',
};

/** What a diary line is about, read from its words: the chip's glyph and colour. */
export function diaryLook(entry: { actor_type: string; text: string }): { icon: IconName; tone: ChipTone } {
    const text = entry.text.toLowerCase();
    if (/rolled .*back|roll(ed)? back|rollback/.test(text)) return { icon: 'rollback', tone: 'warn' };
    if (/fail|down|denied|error|refused/.test(text))
        return { icon: /server/.test(text) ? 'server' : 'alert', tone: 'bad' };
    if (entry.actor_type === 'agent') return { icon: 'agent', tone: 'brand' };
    if (/token/.test(text)) return { icon: 'token', tone: 'neutral' };
    if (/backup|database/.test(text)) return { icon: 'database', tone: 'neutral' };
    if (/deploying|setting up|provision/.test(text)) return { icon: 'deploy', tone: 'info' };
    if (/deployed|is live|shipped|out in/.test(text))
        return { icon: entry.actor_type === 'github' ? 'github' : 'deploy', tone: 'ok' };
    if (entry.actor_type === 'github') return { icon: 'github', tone: 'neutral' };
    if (/server/.test(text)) return { icon: 'server', tone: 'neutral' };
    return { icon: actorIconFor(entry.actor_type), tone: 'neutral' };
}

/** The 28px glyph tile a diary line starts with. */
export function DiaryChip({ entry, className }: { entry: { actor_type: string; text: string }; className?: string }) {
    const look = diaryLook(entry);
    return (
        <span
            aria-hidden="true"
            className={cn('grid size-7 shrink-0 place-items-center rounded-md border', chipClass[look.tone], className)}
        >
            <Icon name={look.icon} size={14} />
        </span>
    );
}

/**
 * The activity feed, newest first, as E's feed: a glyph tile that says what
 * happened (a rollback in amber, a failure in red, an agent in green), the
 * sentence, a mono line of ids, and the time on the right. New rows from a
 * poll fade in, settle 6px down, and carry a brief green wash.
 */
export function DiaryList({ entries, className }: { entries: DiaryEntry[]; className?: string }) {
    const fresh = useNewIds(entries.map((entry) => entry.id));
    return (
        <ol className={cn('flex flex-col', className)}>
            {entries.map((entry) => {
                const extra = metaText(entry.meta);
                return (
                    <li
                        key={entry.id}
                        className={cn(
                            'relative grid grid-cols-[28px_minmax(0,1fr)_auto] items-start gap-x-[11px] rounded-md px-2 py-[9px] transition-colors duration-[120ms] hover:bg-hover',
                            fresh.has(entry.id) && 'ui-new-row',
                        )}
                    >
                        <DiaryChip entry={entry} />
                        <div className="min-w-0">
                            <p className="text-[12.5px] leading-[1.35] text-fg">
                                <strong className="font-semibold">{entry.actor_name}</strong>{' '}
                                {entry.target_url ? (
                                    <Link href={entry.target_url} className="stretch-link hover:underline">
                                        {noBreakIdents(entry.text)}
                                    </Link>
                                ) : (
                                    noBreakIdents(entry.text)
                                )}
                            </p>
                            {extra && (
                                <p className="mt-[3px] truncate font-mono text-[11px] text-fg-subtle" title={extra}>
                                    {extra}
                                </p>
                            )}
                        </div>
                        <Time
                            at={entry.time}
                            mode="short"
                            className="num pt-px text-[11px] whitespace-nowrap text-fg-subtle"
                        />
                    </li>
                );
            })}
        </ol>
    );
}
