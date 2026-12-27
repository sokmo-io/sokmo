import { memo, useId, useMemo, useState, type CSSProperties } from 'react';

import { Card, CardHeader } from '@/components/Card';
import { ChevronDown, ChevronRight } from '@/components/icons';
import { cn } from '@/lib/cn';
import { formatNumber, plural } from '@/lib/format';
import { clockOf, countedOver, shownMessage, whenOf, type LogDigest, type LogKindRow } from '@/lib/logDigest';

/** So many stand here at first, and so many more come with each press. */
const SHOWN = 5;
const MORE = 20;
const PARTS = 24;

/** A small picture of when: a bar where the message came, a dash where it did not. */
function When({ counts, level }: { counts: number[]; level: LogKindRow['level'] }) {
    const top = Math.max(...counts);
    return (
        <span aria-hidden="true" className="flex h-6 items-end gap-0.5 max-md:hidden">
            {counts.map((count, i) => (
                <i
                    key={i}
                    className={cn(
                        'block flex-1 rounded-[1px]',
                        count === 0 ? 'bg-line' : level === 'err' ? 'bg-cell-bad' : 'bg-cell-warn',
                    )}
                    style={{ height: count === 0 ? 2 : 6 + (count / top) * 18 }}
                />
            ))}
        </span>
    );
}

interface RowProps {
    kind: LogKindRow;
    span: LogDigest['span'];
    picked: boolean;
    onPick: (key: string) => void;
}

const Row = memo(
    function Row({ kind, span, picked, onPick }: RowProps) {
        const { level, messages, times, lines } = kind;
        const { from } = messages[0];
        const count = messages.length;
        const pieces = shownMessage(messages);
        const clock = clockOf(span, true);
        const at = (index: 0 | 1) => {
            const time = times[index * (count - 1)];
            return Number.isNaN(time) ? `line ${lines[index]}` : clock(time);
        };
        const name = level === 'err' ? 'Error' : 'Warning';
        return (
            <button
                type="button"
                aria-pressed={picked}
                onClick={() => onPick(kind.key)}
                className="group focus-inset grid w-full grid-cols-[var(--count)_minmax(0,1fr)_14px] items-center gap-x-3 px-4 py-2.5 text-left transition-colors duration-[120ms] hover:bg-hover aria-pressed:bg-selected md:grid-cols-[var(--count)_minmax(0,1fr)_170px_116px_14px] md:gap-x-3.5"
            >
                <span
                    className={cn(
                        'nums text-[18px] leading-6 font-semibold tracking-[-0.02em]',
                        level === 'err' ? 'text-danger-fg' : 'text-attention-fg',
                    )}
                >
                    {formatNumber(count)}
                    <span className="sr-only">{count === 1 ? ' time:' : ' times:'}</span>
                </span>
                <span className="min-w-0">
                    <span className="line-clamp-2 font-mono text-[12px] leading-[18px] text-fg [overflow-wrap:anywhere]">
                        {pieces.map(({ text, differs }, i) =>
                            differs ? (
                                <mark
                                    key={i}
                                    className="rounded-sm bg-info-muted box-decoration-clone px-[3px] text-info-fg"
                                >
                                    {text}
                                </mark>
                            ) : (
                                text
                            ),
                        )}
                    </span>
                    <span className="mt-0.5 flex min-w-0 flex-wrap items-center gap-x-2 text-[11.5px] leading-4 text-fg-muted">
                        {kind.news && <span className="rounded-full bg-danger-muted px-1.5 text-danger-fg">New</span>}
                        <span title={from ?? undefined} className="-my-1 min-w-0 truncate py-1">
                            {from ? `${name}, ${from}` : name}
                        </span>
                        <span className="nums whitespace-nowrap md:hidden">
                            {count === 1 ? at(0) : `${at(0)} to ${at(1)}`}
                        </span>
                    </span>
                </span>
                {span ? <When counts={whenOf(times, span, PARTS)} level={level} /> : <span className="max-md:hidden" />}
                <span className="nums text-[11.5px] leading-4 whitespace-nowrap text-fg-muted max-md:hidden">
                    {count === 1 ? (
                        at(0)
                    ) : (
                        <>
                            <span className="block">first {at(0)}</span>
                            <span className="block">last {at(1)}</span>
                        </>
                    )}
                </span>
                <ChevronRight
                    size={14}
                    aria-hidden="true"
                    className="ui-chevron text-fg-subtle group-aria-pressed:rotate-90 group-aria-pressed:text-fg"
                />
            </button>
        );
    },
    // A digest is made anew for each batch of lines. The row is the same while nothing was added to it or taken off.
    (a, b) =>
        a.picked === b.picked &&
        a.onPick === b.onPick &&
        a.kind.key === b.kind.key &&
        a.kind.news === b.kind.news &&
        a.kind.messages.length === b.kind.messages.length &&
        a.kind.lines[0] === b.kind.lines[0] &&
        a.kind.lines[1] === b.kind.lines[1] &&
        moved(a.span, b.span) < 1 / PARTS,
);

/** How far the time on show went on, as a share of it. Less than one bar of the small picture is not drawn again. */
function moved(a: LogDigest['span'], b: LogDigest['span']): number {
    if (!a || !b) return a === b ? 0 : 1;
    return (Math.abs(a[0] - b[0]) + Math.abs(a[1] - b[1])) / (b[1] - b[0] || 1);
}

/** Every kind of error or warning as one row. Pressing it shows its lines. */
export function SameMessages({
    digest,
    picked,
    onPick,
}: {
    digest: LogDigest;
    /** The key of the message whose lines are shown. */
    picked: string | null;
    onPick: (key: string) => void;
}) {
    const id = useId();
    const [most, setMost] = useState(SHOWN);
    const { kinds, span } = digest;
    const rows = useMemo(() => kinds.slice(0, most), [kinds, most]);
    if (!kinds.length) return null;
    const left = kinds.length - rows.length;
    const digits = Math.max(...rows.map(({ messages }) => formatNumber(messages.length).length));
    return (
        <Card as="section" aria-labelledby={id}>
            <CardHeader
                id={id}
                icon="logs"
                title="The same message, counted once"
                description={`${plural(kinds.length, 'kind')} in ${countedOver(digest)}`}
            />
            <ul
                className="divide-y divide-line-muted border-t border-line-muted"
                style={{ '--count': `max(30px, ${digits * 11}px)` } as CSSProperties}
            >
                {rows.map((kind) => (
                    <li key={kind.key}>
                        <Row kind={kind} span={span} picked={picked === kind.key} onPick={onPick} />
                    </li>
                ))}
            </ul>
            {(left > 0 || most > SHOWN) && (
                <button
                    type="button"
                    onClick={() => setMost(left > 0 ? most + MORE : SHOWN)}
                    className="focus-inset flex h-9 w-full items-center justify-center gap-1.5 rounded-b-inner border-t border-line-muted text-[12px] font-medium text-fg-muted transition-colors duration-[120ms] hover:bg-hover hover:text-fg"
                >
                    <span className="trim-text">{left > 0 ? `${formatNumber(left)} more` : 'Show fewer'}</span>
                    <ChevronDown size={14} aria-hidden="true" className={cn(left === 0 && 'rotate-180')} />
                </button>
            )}
        </Card>
    );
}
