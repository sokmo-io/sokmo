import { Link } from '@inertiajs/react';
import { Fragment, useLayoutEffect, useRef, useState, type ReactNode } from 'react';

import { useListMotion } from '@/hooks/useListMotion';
import { cn } from '@/lib/cn';
import { actorIconFor, type IconName } from '@/lib/status';
import type { DiaryEntry, DiaryMeta } from '@/types/models';

import { Icon } from './Icon';
import { Time } from './Time';

const CODE = /^[a-z]+(_[a-z]+)+$/;

function metaText(meta: DiaryMeta | null | undefined): string {
    if (!meta) {
        return '';
    }
    if (typeof meta === 'string') {
        return meta;
    }
    // Ids (deployment_id ...) and raw timestamps (expires_at ...) mean nothing to a reader. The sentence
    // already says that a call came over MCP, what it was about and where something moved.
    return (
        Object.entries(meta)
            .filter(
                ([key]) =>
                    !['id', 'via', 'target', 'command', 'project', 'sites'].includes(key) && !/_(id|at)$/.test(key),
            )
            // Codes such as `not_found` and `health_check` read as words.
            .map(([, value]) => (typeof value === 'string' && CODE.test(value) ? value.replaceAll('_', ' ') : value))
            .filter((value): value is string | number => typeof value === 'string' || typeof value === 'number')
            .map((value) => (typeof value === 'string' && /^[0-9a-f]{40}$/.test(value) ? value.slice(0, 7) : value))
            .join(' · ')
    );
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
    // First, because the rest of the sentence is a name people chose.
    if (/storage connection/.test(text)) return { icon: 'backup', tone: 'neutral' };
    if (/status page|an incident on/.test(text)) return { icon: 'health', tone: 'neutral' };
    if (/rolled .*back|roll(ed)? back|rollback/.test(text)) return { icon: 'rollback', tone: 'warn' };
    if (/fail|\bdown\b|denied|error|refused/.test(text))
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
 * poll push the others down and fade in.
 */
export function DiaryList({
    entries,
    shown = entries.length,
    className,
}: {
    entries: DiaryEntry[];
    /** Entries past this count keep their place but are hidden from sight, focus and screen readers. */
    shown?: number;
    className?: string;
}) {
    const list = useListMotion<HTMLOListElement>(entries.map((entry) => entry.id));
    return (
        <ol ref={list} className={cn('relative flex flex-col', className)}>
            {entries.map((entry, index) => {
                const extra = metaText(entry.meta);
                return (
                    <li
                        key={entry.id}
                        data-item={entry.id}
                        className={cn(
                            'relative grid grid-cols-[28px_minmax(0,1fr)_auto] items-start gap-x-[11px] rounded-md px-2 py-[9px] transition-colors duration-[120ms] hover:bg-hover',
                            index >= shown && 'invisible',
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

/**
 * The feed beside a taller card: on wide screens it takes the height that card gives the row and shows
 * the entries that fit whole. Stacked on smaller screens it shows `stacked` entries.
 */
export function FittedDiaryList({ entries, stacked }: { entries: DiaryEntry[]; stacked: number }) {
    const box = useRef<HTMLDivElement>(null);
    const [shown, setShown] = useState(stacked);

    useLayoutEffect(() => {
        const element = box.current;
        const wide = window.matchMedia?.('(min-width: 80rem)');
        if (!element || !wide || typeof ResizeObserver === 'undefined') {
            return;
        }
        const measure = () => {
            // Offsets, because rows on their way to a new place have a transform.
            const rows = [...element.querySelectorAll<HTMLElement>('[data-item]')];
            const fits = rows.filter((row) => row.offsetTop + row.offsetHeight <= element.clientHeight);
            setShown(wide.matches ? fits.length : stacked);
        };
        measure();
        const observer = new ResizeObserver(measure);
        observer.observe(element);
        return () => observer.disconnect();
    }, [entries, stacked]);

    return (
        <div ref={box} className="relative min-h-0 xl:min-h-[190px] xl:flex-1">
            <DiaryList
                entries={entries}
                shown={shown}
                className="px-2 pb-2 max-xl:[&>.invisible]:hidden xl:absolute xl:inset-0 xl:overflow-hidden"
            />
        </div>
    );
}
