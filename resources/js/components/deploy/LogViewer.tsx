import { Check, ChevronDown, ChevronUp, Clock, Copy, Download, Search, WrapText, X } from '@/components/icons';
import { stripAnsi, tokensFor } from './logTokens';
import {
    memo,
    useCallback,
    useEffect,
    useLayoutEffect,
    useMemo,
    useRef,
    useState,
    useSyncExternalStore,
    type KeyboardEvent as ReactKeyboardEvent,
    type MouseEvent as ReactMouseEvent,
    type ReactNode,
} from 'react';

import { NewPill } from '@/components/NewPill';
import { useLiveHold } from '@/hooks/useLiveHold';
import { usePersistentChoice } from '@/hooks/usePersistentChoice';
import { announce } from '@/lib/announce';
import { cn } from '@/lib/cn';
import { useHotkeysOn } from '@/hooks/useHotkeys';
import { useRovingFocus } from '@/hooks/useRovingFocus';
import { formatClock, plural, pluralWord } from '@/lib/format';
import { ariaKeys } from '@/lib/hotkeys';
import { sameKey } from '@/lib/logMessage';
import { canMove, EASE_OUT } from '@/lib/motion';
import type { LogKind, LogLine } from '@/types/models';

/*
 * The deploy log as a tool: search, level filter, linkable line numbers,
 * copy and download, wrap, follow while live, and runs of near-identical
 * lines folded into one row. Line numbers are 1-based everywhere a person
 * sees them (#L5); indices into `lines` are 0-based.
 */

/** Fired with a LineRange when something outside the viewer points at lines of the full log. */
export const LOG_LINES_EVENT = 'sokmo:log-lines';

/** 1-based, inclusive. */
export interface LineRange {
    from: number;
    to: number;
}

export function parseLineHash(hash: string): LineRange | null {
    const match = /^#L(\d+)(?:-L?(\d+))?$/.exec(hash);
    if (!match) {
        return null;
    }
    const a = Number(match[1]);
    const b = match[2] ? Number(match[2]) : a;
    return { from: Math.min(a, b), to: Math.max(a, b) };
}

export function lineHash(range: LineRange): string {
    return range.from === range.to ? `#L${range.from}` : `#L${range.from}-L${range.to}`;
}

/**
 * Points the address bar at lines of the full log and tells the viewer.
 * replaceState keeps Inertia's page state and makes no history entry or visit.
 */
export function goToLines(range: LineRange): void {
    window.history.replaceState(window.history.state, '', lineHash(range));
    window.dispatchEvent(new CustomEvent<LineRange>(LOG_LINES_EVENT, { detail: range }));
}

/** The number a person sees for a line: the backend's `n`, else its place from 1. */
export function lineNumber(lines: LogLine[], index: number): number {
    return lines[index]?.n ?? index + 1;
}

/** The index of the line numbered `n`, or -1. */
export function lineIndex(lines: LogLine[], n: number): number {
    const guess = n - 1;
    if (guess >= 0 && guess < lines.length && lineNumber(lines, guess) === n) {
        return guess;
    }
    return lines.findIndex((line, index) => lineNumber(lines, index) === n);
}

const MIN_FOLD = 3;
/** Above this many rows only the visible window is drawn, at a fixed row height. */
const VIRTUAL_AFTER = 2000;
// Virtual rows must match the line-number link's touch target after rotation too.
const TOUCH_ROWS = '(width < 1024px), (any-pointer: coarse)';
function watchRowHeight(update: () => void) {
    const media = window.matchMedia(TOUCH_ROWS);
    media.addEventListener('change', update);
    return () => media.removeEventListener('change', update);
}
const OVERSCAN = 30;
/** Within this many px of the bottom counts as "at the bottom" for follow mode. */
const FOLLOW_SLACK = 40;
/** Rows at the end are always laid out in full, so that following knows how tall the new ones are. */
const TAIL = 40;
const GLIDE_MS = 400;
/** New lines are spoken together, at most this often. */
const SPEAK_EVERY = 10_000;

function sameLine(a: LogLine, b: LogLine): boolean {
    return a.n === b.n && a.msg === b.msg && a.kind === b.kind && a.t === b.t;
}

/** The lines with the objects of the last time for those that did not change: a poll sends the whole log again. */
function useKeptLines(lines: LogLine[]): LogLine[] {
    const kept = useRef(lines);
    if (kept.current !== lines) {
        const before = kept.current;
        const next = lines.map((line, i) => (before[i] && sameLine(before[i], line) ? before[i] : line));
        const same = next.length === before.length && next.every((line, i) => line === before[i]);
        kept.current = same ? before : next;
    }
    return kept.current;
}

type Row =
    /** `run` is the unfolded run that this line is the first of. */
    { type: 'line'; index: number; run?: number[] } | { type: 'fold'; indices: number[] };

/** Rows for the given line indices, folding runs of 3+ unless expanded or holding a line that must show. */
function buildRows(
    lines: LogLine[],
    indices: number[],
    expanded: ReadonlySet<number>,
    reveal: ReadonlySet<number>,
    fold: boolean,
): Row[] {
    if (!fold) return indices.map((index) => ({ type: 'line', index }));
    const rows: Row[] = [];
    let i = 0;
    while (i < indices.length) {
        const key = sameKey(lines[indices[i]]);
        let j = i + 1;
        while (j < indices.length && indices[j] === indices[j - 1] + 1 && sameKey(lines[indices[j]]) === key) {
            j++;
        }
        const run = indices.slice(i, j);
        const open = run.length >= MIN_FOLD && run.some((at) => reveal.has(at) || expanded.has(lineNumber(lines, at)));
        if (run.length >= MIN_FOLD && !open) {
            rows.push({ type: 'fold', indices: run });
        } else {
            run.forEach((index, k) =>
                rows.push({
                    type: 'line',
                    index,
                    run: k === 0 && run.length >= MIN_FOLD ? run : undefined,
                }),
            );
        }
        i = j;
    }
    return rows;
}

function rowHas(row: Row, index: number): boolean {
    return row.type === 'line' ? row.index === index : row.indices.includes(index);
}

function countIn(text: string, query: string): number {
    if (!query) {
        return 0;
    }
    const haystack = stripAnsi(text).toLowerCase();
    let count = 0;
    let from = 0;
    for (;;) {
        const at = haystack.indexOf(query, from);
        if (at === -1) {
            return count;
        }
        count++;
        from = at + query.length;
    }
}

/** The text with every match marked; `current` is the occurrence (0-based) that is the current match. */
function Highlight({ text: raw, query, current }: { text: string; query: string; current: number }): ReactNode {
    if (!query) {
        return tokensFor(raw).map((token, i) =>
            token.tone ? (
                <span key={i} className={token.tone}>
                    {token.text}
                </span>
            ) : (
                token.text
            ),
        );
    }
    const text = stripAnsi(raw);
    const haystack = text.toLowerCase();
    const parts: ReactNode[] = [];
    let from = 0;
    let n = 0;
    for (;;) {
        const at = haystack.indexOf(query, from);
        if (at === -1) {
            break;
        }
        if (at > from) {
            parts.push(text.slice(from, at));
        }
        const isCurrent = n === current;
        parts.push(
            <mark
                key={at}
                data-current-match={isCurrent ? '' : undefined}
                className={cn(
                    'rounded-[2px] text-inherit',
                    isCurrent
                        ? 'bg-info-emphasis text-fg-on-emphasis'
                        : 'bg-info-muted text-code-fg ring-1 ring-info-line',
                )}
            >
                {text.slice(at, at + query.length)}
            </mark>,
        );
        from = at + query.length;
        n++;
    }
    parts.push(text.slice(from));
    return parts;
}

// The log well takes the theme's code tokens: paper in light, near-black in dark.
const kindRow: Record<LogKind, string> = {
    info: 'text-code-fg',
    warn: 'text-attention-fg',
    err: 'text-danger-fg',
    ok: 'text-success-fg',
};

/** Error rows get a tint and a 2px rule; a selected row's own tint and rule replace them. */
const errorTint = 'bg-danger-muted shadow-[inset_2px_0_0_var(--color-danger-emphasis)]';

const kindSpoken: Record<LogKind, string> = {
    info: '',
    warn: 'Warning: ',
    err: 'Error: ',
    ok: '',
};

const selectedRow = 'bg-info-muted shadow-[inset_2px_0_0_var(--color-info-fg)] [&>a]:text-code-fg [&>a]:font-medium';

interface LineRowProps {
    line: LogLine;
    n: number;
    /** Columns: the gutter's width in characters, and whether the time column shows. */
    digits: number;
    showTime: boolean;
    wrap: boolean;
    query?: string;
    currentNth?: number;
    selected?: boolean;
    /** Gives the row its #L id; only the full log does, so ids stay unique. */
    anchor?: boolean;
    onGutter: OnGutter;
    /** How many lines the run has that starts here and can fold again. */
    refold?: number;
    onToggle: OnToggle;
    fixedHeight?: boolean;
    tail?: boolean;
}

type OnGutter = (event: ReactMouseEvent<HTMLAnchorElement>, line: number, to?: number) => void;
/** Opens or folds the run from one line number to another. */
type OnToggle = (from: number, to: number, open: boolean) => void;

/** A row that was drawn once keeps its height when it is skipped, so nothing under it moves. */
const remembered = '[contain-intrinsic-size:auto_22px]';
const offScreen = '[content-visibility:auto]';

function gridColumns(showTime: boolean): string {
    return showTime
        ? `grid-cols-[var(--gutter)_minmax(0,1fr)] sm:grid-cols-[var(--gutter)_9ch_minmax(0,1fr)]`
        : `grid-cols-[var(--gutter)_minmax(0,1fr)]`;
}

/** Memoised: with thousands of lines on the page only the new ones may cost anything. */
const LineRow = memo(function LineRow({
    line,
    n,
    digits,
    showTime,
    wrap,
    query = '',
    currentNth = -1,
    selected = false,
    anchor = false,
    onGutter,
    refold = 0,
    onToggle,
    fixedHeight = false,
    tail = false,
}: LineRowProps) {
    return (
        <div
            id={anchor ? `L${n}` : undefined}
            data-line={n}
            style={{ ['--gutter' as string]: `max(var(--touch-gutter, 0px), ${digits + 1}ch)` }}
            className={cn(
                // Off-screen rows skip layout and paint, so a long log scrolls smoothly even unvirtualised.
                'relative grid scroll-mt-12 gap-x-3 pr-4 pl-3',
                remembered,
                !tail && offScreen,
                gridColumns(showTime),
                fixedHeight && 'h-[22px] max-lg:h-11 pointer-coarse:h-11 overflow-hidden',
                kindRow[line.kind],
                selected ? selectedRow : line.kind === 'err' && errorTint,
            )}
        >
            <a
                href={`#L${n}`}
                onClick={(event) => onGutter(event, n)}
                aria-label={`Line ${n}`}
                className="tap-compact nums rounded-sm text-right after:h-full! text-code-muted select-none hover:text-code-fg hover:underline"
            >
                {n}
            </a>
            {showTime && (
                <span aria-hidden="true" className="nums text-code-muted select-none max-sm:hidden">
                    {formatClock(line.t)}
                </span>
            )}
            <span className={cn('min-w-0', wrap ? 'whitespace-pre-wrap [overflow-wrap:anywhere]' : 'whitespace-pre')}>
                {kindSpoken[line.kind] && <span className="sr-only">{kindSpoken[line.kind]}</span>}
                <Highlight text={line.msg} query={query} current={currentNth} />
                {refold > 0 && <Refold count={refold} onFold={() => onToggle(n, n + refold - 1, false)} />}
            </span>
        </div>
    );
});

function FoldRow({
    lines,
    indices,
    digits,
    showTime,
    wrap,
    query = '',
    matches = 0,
    onToggle,
    onGutter,
    fixedHeight = false,
}: {
    lines: LogLine[];
    indices: number[];
    digits: number;
    showTime: boolean;
    wrap: boolean;
    query?: string;
    matches?: number;
    onToggle: OnToggle;
    onGutter: OnGutter;
    fixedHeight?: boolean;
}) {
    const first = lines[indices[0]];
    const from = lineNumber(lines, indices[0]);
    const to = lineNumber(lines, indices[indices.length - 1]);
    return (
        <div
            data-line={from}
            style={{ ['--gutter' as string]: `max(var(--touch-gutter, 0px), ${digits + 1}ch)` }}
            className={cn(
                'relative grid gap-x-3 pr-4 pl-3',
                remembered,
                offScreen,
                gridColumns(showTime),
                fixedHeight && 'h-[22px] max-lg:h-11 pointer-coarse:h-11 overflow-hidden',
                kindRow[first.kind],
                first.kind === 'err' && errorTint,
            )}
        >
            <a
                href={lineHash({ from, to })}
                onClick={(event) => onGutter(event, from, to)}
                aria-label={`Lines ${from} to ${to}`}
                className="tap-compact nums rounded-sm text-right after:h-full! text-code-muted select-none hover:text-code-fg hover:underline"
            >
                {from}
            </a>
            {showTime && (
                <span aria-hidden="true" className="nums text-code-muted select-none max-sm:hidden">
                    {formatClock(first.t)}
                </span>
            )}
            <span className={cn('min-w-0', wrap ? 'whitespace-pre-wrap [overflow-wrap:anywhere]' : 'whitespace-pre')}>
                {kindSpoken[first.kind] && <span className="sr-only">{kindSpoken[first.kind]}</span>}
                <Highlight text={first.msg} query={query} current={-1} />
                <button
                    type="button"
                    onClick={() => onToggle(from, to, true)}
                    aria-expanded={false}
                    aria-label={`Show all ${indices.length} similar lines, ${from} to ${to}${matches ? `, ${matches} matches` : ''}`}
                    className="tap-compact nums ml-2 inline-flex h-[18px] items-center gap-1 rounded-sm bg-code-line px-1.5 align-[1px] font-sans text-[11px] font-medium text-code-fg hover:bg-line-strong/40"
                >
                    ×{indices.length}
                    {matches > 0 && <span className="text-info-fg">· {matches}</span>}
                </button>
            </span>
        </div>
    );
}

/** A collapse control on the first line of an expanded run. */
function Refold({ count, onFold }: { count: number; onFold: () => void }) {
    return (
        <button
            type="button"
            onClick={onFold}
            aria-expanded={true}
            aria-label={`Fold the ${count} similar lines`}
            className="tap-compact nums ml-2 inline-flex h-[18px] items-center gap-0.5 rounded-sm px-1.5 align-[1px] font-sans text-[11px] font-medium text-code-muted ring-1 ring-code-line ring-inset hover:text-code-fg"
        >
            ×{count}
            <ChevronUp size={11} aria-hidden="true" />
        </button>
    );
}

function download(name: string, text: string) {
    const url = URL.createObjectURL(new Blob([text], { type: 'text/plain;charset=utf-8' }));
    const link = document.createElement('a');
    link.href = url;
    link.download = name;
    document.body.append(link);
    link.click();
    link.remove();
    window.setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function asText(lines: LogLine[]): string {
    return `${lines.map((line) => `${line.t}  ${stripAnsi(line.msg)}`).join('\n')}\n`;
}

function isTyping(target: EventTarget | null): boolean {
    return (
        target instanceof HTMLElement &&
        Boolean(target.closest('input, textarea, select, [contenteditable=""], [contenteditable="true"]'))
    );
}

type Level = 'all' | 'warn' | 'err';
const toggleChoices = ['on', 'off'] as const;

const toolButton =
    'inline-flex size-8 shrink-0 items-center justify-center rounded-md text-code-muted transition-colors duration-100 hover:bg-code-line hover:text-code-fg disabled:pointer-events-none disabled:opacity-40 aria-pressed:bg-code-line aria-pressed:text-code-fg max-lg:size-11 pointer-coarse:size-11';

/** Only a part of the lines, picked outside the viewer. It stands as a chip among the tools. */
export interface LogPick {
    /** The same while lines come and the label follows them. */
    id: string;
    /** The numbers of its lines. */
    only: ReadonlySet<number>;
    label: string;
    /** They are all one message, so none of them is folded away. */
    same: boolean;
    clear: () => void;
}

interface Counts {
    all: number;
    warn: number;
    err: number;
}

export interface LogViewerProps {
    lines: LogLine[];
    /** Follow new lines while the reader is at the end, and hold still while they are not. */
    live?: boolean;
    /** The page says itself what changed, so new lines are not spoken. */
    quiet?: boolean;
    /** Hears when the reader leaves the live end and when they are back. */
    onHold?: (held: boolean) => void;
    startAtEnd?: boolean;
    /** The number of the line that shows the error, when the page knows better than "the first one". */
    errorLine?: number | null;
    /** The name a download is saved under, e.g. "shop.example.com-e19c3f4.log". */
    fileName: string;
    label?: string;
    /** Stands in a card, which has the edge. */
    flush?: boolean;
    /** What the page counts where it knows better than one by one, such as a stack trace as one error. */
    counts?: Counts;
    pick?: LogPick | null;
    className?: string;
}

export const LogViewer = memo(function LogViewer({
    lines: allLines,
    live = false,
    quiet = false,
    onHold,
    startAtEnd = live,
    errorLine,
    fileName,
    label = 'Deploy log',
    flush = false,
    counts: known,
    pick = null,
    className,
}: LogViewerProps) {
    const rowHeight = useSyncExternalStore(
        watchRowHeight,
        () => (window.matchMedia(TOUCH_ROWS).matches ? 44 : 22),
        () => 22,
    );
    const [query, setQuery] = useState('');
    const [level, setLevel] = useState<Level>('all');
    const tools = useRovingFocus(level);
    const [wrap, setWrap] = usePersistentChoice('sokmo:log-wrap', toggleChoices, 'on');
    const [times, setTimes] = usePersistentChoice('sokmo:log-times', toggleChoices, 'on');
    const showTime = times === 'on';
    const [expanded, setExpanded] = useState<Set<number>>(() => new Set());
    const [selection, setSelection] = useState<LineRange | null>(null);
    const [anchor, setAnchor] = useState<number | null>(null);
    const [matchIndex, setMatchIndex] = useState(0);
    const [copied, setCopied] = useState<'all' | 'selection' | null>(null);
    const [hasSelection, setHasSelection] = useState(false);
    const [scrollTop, setScrollTop] = useState(0);
    const [viewHeight, setViewHeight] = useState(560);

    const root = useRef<HTMLDivElement>(null);
    const scroller = useRef<HTMLDivElement>(null);
    const search = useRef<HTMLInputElement>(null);
    const pendingScroll = useRef<{ line: number; page: boolean } | null>(null);
    const stopBringing = useRef<(() => void) | null>(null);
    const glide = useRef<HTMLDivElement>(null);
    const rowsBox = useRef<HTMLDivElement>(null);

    const all = useKeptLines(allLines);
    const lastNumber = lineNumber(all, all.length - 1);
    /** Whether the box is at its end, as of the last scroll. */
    const pinned = useRef(startAtEnd);
    function atEnd() {
        const box = scroller.current;
        if (box) pinned.current = box.scrollHeight - box.scrollTop - box.clientHeight <= FOLLOW_SLACK;
        return pinned.current;
    }
    const { held, check, release } = useLiveHold(all.length > 0 ? lastNumber : undefined, live, atEnd);
    // Lines that arrive while someone reads further up wait outside the page, so that nothing there can change.
    const lines = useMemo(() => {
        if (held === null) return all;
        let end = all.length;
        while (end > 0 && lineNumber(all, end - 1) > held) end--;
        return end === all.length ? all : all.slice(0, end);
    }, [all, held]);
    const following = live && held === null;
    const waiting = useMemo(
        () =>
            all
                .slice(lines.length)
                .filter((line) => (level === 'all' || line.kind === level) && (!pick || pick.only.has(line.n ?? 0)))
                .length,
        [all, lines.length, level, pick],
    );
    useEffect(() => onHold?.(held !== null), [held !== null, onHold]);

    const q = query.trim().toLowerCase();
    const counted = useMemo(() => {
        let warn = 0;
        let err = 0;
        for (const line of all) {
            if (line.kind === 'warn') warn++;
            if (line.kind === 'err') err++;
        }
        return { all: all.length, warn, err };
    }, [all]);
    const counts = known ?? counted;

    const indices = useMemo(
        () =>
            lines.flatMap((line, index) =>
                (level === 'all' || line.kind === level) && (!pick || pick.only.has(lineNumber(lines, index)))
                    ? [index]
                    : [],
            ),
        [lines, level, pick],
    );

    // Every occurrence of the query, in reading order.
    const matches = useMemo(() => {
        const found: { index: number; nth: number }[] = [];
        if (!q) {
            return found;
        }
        for (const index of indices) {
            const count = countIn(lines[index].msg, q);
            for (let nth = 0; nth < count; nth++) {
                found.push({ index, nth });
            }
        }
        return found;
    }, [indices, lines, q]);

    const current = matches.length > 0 ? matches[Math.min(matchIndex, matches.length - 1)] : null;

    const reveal = useMemo(() => {
        const set = new Set<number>();
        if (current) {
            set.add(current.index);
        }
        if (selection) {
            lines.forEach((_, index) => {
                const n = lineNumber(lines, index);
                if (n >= selection.from && n <= selection.to) {
                    set.add(index);
                }
            });
        }
        return set;
    }, [current, selection, lines]);

    const rows = useMemo(
        () => buildRows(lines, indices, expanded, reveal, !pick?.same),
        [lines, indices, expanded, reveal, pick?.same],
    );
    const virtual = rows.length > VIRTUAL_AFTER;
    const wrapped = wrap === 'on' && !virtual;
    const digits = String(Math.max(lineNumber(lines, lines.length - 1), 1)).length;
    const firstError = useMemo(() => {
        const first = all.findIndex((line) => line.kind === 'err');
        return errorLine ?? (first >= 0 ? lineNumber(all, first) : null);
    }, [all, errorLine]);

    const matchesPerLine = useMemo(() => {
        const map = new Map<number, number>();
        for (const match of matches) {
            map.set(match.index, (map.get(match.index) ?? 0) + 1);
        }
        return map;
    }, [matches]);

    /** Where the row that holds `line` (a number) is in the box's content. */
    const placeOf = useCallback(
        (line: number) => {
            const box = scroller.current;
            const target = lineIndex(lines, line);
            const rowIndex = target === -1 ? -1 : rows.findIndex((row) => rowHas(row, target));
            if (!box || rowIndex === -1) return null;
            if (virtual) return { element: null, top: rowIndex * rowHeight + 8, height: rowHeight };
            const row = rows[rowIndex];
            const n = lineNumber(lines, row.type === 'line' ? row.index : row.indices[0]);
            const element = box.querySelector<HTMLElement>(`[data-line="${n}"]`);
            if (!element) return null;
            const rect = element.getBoundingClientRect();
            const top = rect.top - box.getBoundingClientRect().top - box.clientTop + box.scrollTop;
            return { element, top, height: rect.height };
        },
        [rows, virtual, lines, rowHeight],
    );

    /** Scrolls the box; a virtual log draws the rows of the new place before the next paint. */
    function scrollBox(top: number) {
        const box = scroller.current;
        if (!box) return;
        box.scrollTop = top;
        if (virtual) setScrollTop(box.scrollTop);
    }

    /** Scrolls the box so the row holding `line` (1-based) sits near its top; optionally brings the box on screen. */
    function scrollToLine(line: number, page: boolean, center = false) {
        const box = scroller.current;
        const place = placeOf(line);
        if (!box || !place) return;
        scrollBox(center ? place.top - box.clientHeight / 2 + place.height / 2 : place.top - 8);
        atEnd();
        if (page) {
            // After the first paint, so Inertia's own scroll restore on load can't undo it.
            const bring = () => {
                const target = place.element ?? root.current;
                const rect = target?.getBoundingClientRect();
                if (target && rect && (rect.top < 0 || rect.bottom > window.innerHeight)) {
                    target.scrollIntoView({ block: 'center' });
                }
            };
            stopBringing.current?.();
            const frame = window.requestAnimationFrame(bring);
            // Inertia restores the page's scroll once it has loaded; check again after it.
            const timer = window.setTimeout(bring, 250);
            stopBringing.current = () => {
                window.cancelAnimationFrame(frame);
                window.clearTimeout(timer);
            };
        }
    }

    const showLines = useCallback(
        (range: LineRange) => {
            const clamped = { from: Math.max(1, range.from), to: Math.max(1, range.to) };
            setSelection(clamped);
            setAnchor(clamped.from);
            // A line the level filter hides can't be shown, so the filter steps aside.
            const hidden = all.some((line, index) => {
                const n = lineNumber(all, index);
                return n >= clamped.from && n <= clamped.to && level !== 'all' && line.kind !== level;
            });
            if (hidden) {
                setLevel('all');
            }
            if (pick && !pick.only.has(clamped.from)) pick.clear();
            if (held !== null && clamped.from > held) release();
            pendingScroll.current = { line: clamped.from, page: true };
        },
        [all, level, held, release, pick],
    );

    // #L5 or #L5-L9 on load, on hash changes, and from links elsewhere on the page.
    useEffect(() => {
        const fromHash = () => {
            const range = parseLineHash(window.location.hash);
            if (range) {
                showLines(range);
            }
        };
        const fromEvent = (event: Event) => showLines((event as CustomEvent<LineRange>).detail);
        window.addEventListener('hashchange', fromHash);
        window.addEventListener(LOG_LINES_EVENT, fromEvent);
        return () => {
            window.removeEventListener('hashchange', fromHash);
            window.removeEventListener(LOG_LINES_EVENT, fromEvent);
        };
    }, [showLines]);

    useEffect(() => {
        const range = parseLineHash(window.location.hash);
        if (range) {
            showLines(range);
        }
        // Only the address the page opened with.
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, []);

    // What someone reads stays where it is on the screen when lines are added above it or the rows change size.
    const reading = useRef<{ lines: LogLine[]; line: number; offset: number } | null>(null);
    if (reading.current?.lines !== lines) {
        const line = following && pinned.current ? null : firstInView(scroller.current, rowsBox.current);
        reading.current = { lines, line: line?.line ?? -1, offset: line?.offset ?? 0 };
    }
    useLayoutEffect(() => {
        const kept = reading.current;
        const place = kept && kept.line !== -1 ? placeOf(kept.line) : null;
        const box = scroller.current;
        if (box && kept && place && Math.abs(place.top - box.scrollTop - kept.offset) >= 1) {
            scrollBox(place.top - kept.offset);
        }
        // Only when the lines change: a filter or a search may move the rows.
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [lines]);

    // At the live end the new lines push the others up in one move.
    const tail = useRef({ last: lastNumber, following, at: 0 });
    useLayoutEffect(() => {
        const before = tail.current;
        const now = performance.now();
        const arrived = lastNumber > before.last;
        tail.current = { last: lastNumber, following, at: arrived ? now : before.at };
        const box = scroller.current;
        if (!box || !following || pendingScroll.current) return;
        if (!pinned.current) return;
        scrollBox(box.scrollHeight);
        // Lines that stream in faster than a move takes would never stand still.
        if (!arrived || !before.following || now - before.at < GLIDE_MS + 50 || !canMove()) return;
        const added = [...(rowsBox.current?.children ?? [])].filter(
            (row) => Number((row as HTMLElement).dataset.line) > before.last,
        );
        const height = added.reduce((sum, row) => sum + row.getBoundingClientRect().height, 0);
        if (height === 0 || height > box.clientHeight) return;
        glide.current?.getAnimations().forEach((animation) => animation.cancel());
        glide.current?.animate([{ transform: `translateY(${height}px)` }, { transform: 'none' }], {
            duration: GLIDE_MS,
            easing: EASE_OUT,
        });
        added.forEach((row, i) =>
            row.animate([{ opacity: 0 }, { opacity: 1 }], {
                duration: 300,
                delay: Math.min(i * 30, 240),
                easing: EASE_OUT,
                fill: 'backwards',
            }),
        );
    }, [lastNumber, following, virtual]);

    // Rows get their real height when they are first drawn, which can be after the scroll to the end.
    useEffect(() => {
        const content = rowsBox.current;
        const box = scroller.current;
        if (!content || !box || !following) return;
        const observer = new ResizeObserver(() => {
            if (pinned.current) box.scrollTop = box.scrollHeight;
        });
        observer.observe(content);
        return () => observer.disconnect();
    }, [following, rows.length === 0]);

    const spoken = useRef({ last: lastNumber, at: 0 });
    useEffect(() => {
        if (!live || quiet || lastNumber < spoken.current.last) {
            spoken.current.last = lastNumber;
            return;
        }
        if (lastNumber === spoken.current.last) return;
        const timer = window.setTimeout(
            () => {
                const fresh = all.filter((_, index) => lineNumber(all, index) > spoken.current.last);
                const errors = fresh.filter((line) => line.kind === 'err').length;
                spoken.current = { last: lastNumber, at: Date.now() };
                announce(`${plural(fresh.length, 'new log line')}${errors ? `, ${plural(errors, 'error')}` : ''}.`);
            },
            Math.max(0, spoken.current.at + SPEAK_EVERY - Date.now()),
        );
        return () => window.clearTimeout(timer);
    }, [lastNumber, live, quiet, all]);

    // A picked part starts at its first line. After it the reader is back at the live end.
    const picked = useRef(pick?.id);
    useLayoutEffect(() => {
        if (picked.current === pick?.id) return;
        picked.current = pick?.id;
        if (pick?.same) setLevel('all');
        if (pendingScroll.current) return;
        scrollBox(pick ? 0 : (scroller.current?.scrollHeight ?? 0));
        atEnd();
        check();
    }, [pick]);

    useEffect(() => () => stopBringing.current?.(), []);

    // Runs after the rows a scroll needs are on the page.
    useLayoutEffect(() => {
        const pending = pendingScroll.current;
        if (pending) {
            pendingScroll.current = null;
            scrollToLine(pending.line, pending.page);
        }
    });

    // The current match follows Enter and Shift+Enter.
    useLayoutEffect(() => {
        if (current) {
            scrollToLine(lineNumber(lines, current.index), false, true);
        }
        // Scroll when the match moves, not on every row change.
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [current?.index, current?.nth, q]);

    useEffect(() => setMatchIndex(0), [q, level]);

    // A tail opens at its newest line, unless the address points at one.
    useLayoutEffect(() => {
        if (startAtEnd && !parseLineHash(window.location.hash)) {
            scrollBox(scroller.current?.scrollHeight ?? 0);
        }
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, []);

    useEffect(() => {
        const box = scroller.current;
        if (!box) {
            return;
        }
        const observer = new ResizeObserver(() => setViewHeight(box.clientHeight));
        observer.observe(box);
        return () => observer.disconnect();
    }, []);

    // "/" focuses the search, as on GitHub; never while typing or with a dialog open.
    const hotkeysOn = useHotkeysOn();
    useEffect(() => {
        if (!hotkeysOn) return;
        const onKey = (event: KeyboardEvent) => {
            if (event.key !== '/' || event.metaKey || event.ctrlKey || event.altKey || event.defaultPrevented) {
                return;
            }
            if (isTyping(event.target) || document.querySelector('dialog[open], [role="menu"]:not([inert])')) {
                return;
            }
            event.preventDefault();
            search.current?.focus();
            search.current?.select();
        };
        window.addEventListener('keydown', onKey);
        return () => window.removeEventListener('keydown', onKey);
    }, [hotkeysOn]);

    useEffect(() => {
        const onSelection = () => {
            const chosen = window.getSelection();
            setHasSelection(
                Boolean(
                    chosen &&
                    !chosen.isCollapsed &&
                    chosen.anchorNode &&
                    scroller.current?.contains(chosen.anchorNode) &&
                    chosen.toString().trim(),
                ),
            );
        };
        document.addEventListener('selectionchange', onSelection);
        return () => document.removeEventListener('selectionchange', onSelection);
    }, []);

    useEffect(() => {
        if (!copied) {
            return;
        }
        const timer = window.setTimeout(() => setCopied(null), 1500);
        return () => window.clearTimeout(timer);
    }, [copied]);

    function onScroll() {
        const box = scroller.current;
        if (!box) {
            return;
        }
        if (virtual) {
            setScrollTop(box.scrollTop);
        }
        atEnd();
        check();
    }

    function resume() {
        pinned.current = true;
        release();
        // The pill goes away under the pointer or the focus.
        scroller.current?.focus({ preventScroll: true });
    }

    const anchorLine = useRef(anchor);
    anchorLine.current = anchor;
    const onGutter = useCallback<OnGutter>((event, line, to) => {
        if (event.metaKey || event.ctrlKey || event.button !== 0) {
            return; // A new tab gets the plain link.
        }
        event.preventDefault();
        const from = anchorLine.current;
        const range: LineRange =
            event.shiftKey && from !== null
                ? { from: Math.min(from, line), to: Math.max(from, to ?? line) }
                : { from: line, to: to ?? line };
        window.history.replaceState(window.history.state, '', lineHash(range));
        setSelection(range);
        if (!event.shiftKey || from === null) {
            setAnchor(line);
        }
    }, []);

    function step(delta: number) {
        if (matches.length === 0) {
            return;
        }
        setMatchIndex((index) => (index + delta + matches.length) % matches.length);
    }

    function onSearchKey(event: ReactKeyboardEvent<HTMLInputElement>) {
        if (event.key === 'Enter') {
            event.preventDefault();
            step(event.shiftKey ? -1 : 1);
        } else if (event.key === 'Escape') {
            if (query) {
                event.preventDefault();
                setQuery('');
            } else {
                search.current?.blur();
            }
        }
    }

    function copy() {
        if (!navigator.clipboard) {
            return;
        }
        const chosen = hasSelection ? (window.getSelection()?.toString() ?? '') : asText(all);
        navigator.clipboard.writeText(chosen).then(
            () => setCopied(hasSelection ? 'selection' : 'all'),
            () => undefined,
        );
    }

    const onToggle = useCallback<OnToggle>((from, to, open) => {
        setExpanded((previous) => {
            const next = new Set(previous);
            for (let n = from; n <= to; n++) {
                if (open) next.add(n);
                else next.delete(n);
            }
            return next;
        });
    }, []);

    const isSelected = (index: number) =>
        selection !== null && lineNumber(lines, index) >= selection.from && lineNumber(lines, index) <= selection.to;

    function renderRow(row: Row, rowIndex: number) {
        if (row.type === 'fold') {
            return (
                <FoldRow
                    key={`f${lineNumber(lines, row.indices[0])}`}
                    lines={lines}
                    indices={row.indices}
                    digits={digits}
                    showTime={showTime}
                    wrap={wrapped}
                    query={q}
                    matches={row.indices.reduce((sum, index) => sum + (matchesPerLine.get(index) ?? 0), 0)}
                    onToggle={onToggle}
                    onGutter={onGutter}
                    fixedHeight={virtual}
                />
            );
        }
        const n = lineNumber(lines, row.index);
        return (
            <LineRow
                key={n}
                line={lines[row.index]}
                n={n}
                digits={digits}
                showTime={showTime}
                wrap={wrapped}
                query={q}
                currentNth={current && current.index === row.index ? current.nth : -1}
                selected={isSelected(row.index)}
                anchor
                onGutter={onGutter}
                refold={row.run?.length}
                onToggle={onToggle}
                fixedHeight={virtual}
                tail={live && rowIndex >= rows.length - TAIL}
            />
        );
    }

    const start = virtual ? Math.max(0, Math.floor(scrollTop / rowHeight) - OVERSCAN) : 0;
    const end = virtual
        ? Math.min(rows.length, Math.ceil((scrollTop + viewHeight) / rowHeight) + OVERSCAN)
        : rows.length;
    const shown = rows.slice(start, end);

    const matchText = q
        ? matches.length > 0
            ? `${Math.min(matchIndex, matches.length - 1) + 1} of ${matches.length}`
            : 'No matches'
        : '';
    const levels: { key: Level; label: string; count: number }[] = [
        { key: 'all', label: 'All', count: counts.all },
        { key: 'warn', label: 'Warnings', count: counts.warn },
        { key: 'err', label: 'Errors', count: counts.err },
    ];

    return (
        <div
            ref={root}
            className={cn(
                'relative flex min-w-0 flex-col overflow-hidden max-lg:[--touch-gutter:44px] pointer-coarse:[--touch-gutter:44px]',
                flush ? 'rounded-b-inner' : 'card-face',
                className,
            )}
        >
            <div
                {...tools.row}
                role="toolbar"
                aria-label="Log tools"
                className="flex flex-wrap items-center gap-x-1.5 gap-y-2 border-b border-code-line p-2 font-sans text-xs text-code-muted"
            >
                <label className="relative flex h-8 min-w-0 flex-[1_1_0] items-center sm:flex-[0_1_17rem] pointer-coarse:h-11">
                    <span className="sr-only">Search the log</span>
                    <Search
                        size={13}
                        aria-hidden="true"
                        className="pointer-events-none absolute left-2 text-code-muted"
                    />
                    <input
                        ref={search}
                        type="search"
                        value={query}
                        onChange={(event) => setQuery(event.target.value)}
                        onKeyDown={onSearchKey}
                        placeholder="Search"
                        aria-describedby="log-search-count"
                        aria-keyshortcuts={ariaKeys('/')}
                        className={cn(
                            'h-full w-full min-w-0 rounded-md border border-code-line bg-transparent pl-7 text-[13px] text-code-fg outline-none placeholder:text-code-muted focus:border-(--color-ring) focus:shadow-[0_0_0_1px_var(--color-ring)] [&::-webkit-search-cancel-button]:hidden',
                            q ? 'pr-[5.5rem]' : 'pr-2 sm:pr-7',
                        )}
                    />
                    <span className="pointer-events-none absolute right-2 flex items-center gap-1">
                        <span id="log-search-count" role="status" className="nums whitespace-nowrap">
                            {matchText}
                        </span>
                        {!q && hotkeysOn && (
                            <kbd
                                aria-hidden="true"
                                className="rounded-sm px-1 font-mono text-[11px] leading-4 ring-1 ring-code-line ring-inset max-sm:hidden"
                            >
                                /
                            </kbd>
                        )}
                    </span>
                </label>
                <button
                    type="button"
                    {...tools.item('previous')}
                    onClick={() => step(-1)}
                    disabled={matches.length === 0}
                    aria-label="Previous match"
                    title="Previous match · Shift+Enter"
                    className={cn(toolButton, !q && 'max-sm:hidden')}
                >
                    <ChevronUp size={15} aria-hidden="true" />
                </button>
                <button
                    type="button"
                    {...tools.item('next')}
                    onClick={() => step(1)}
                    disabled={matches.length === 0}
                    aria-label="Next match"
                    title="Next match · Enter"
                    className={cn(toolButton, !q && 'max-sm:hidden')}
                >
                    <ChevronDown size={15} aria-hidden="true" />
                </button>

                <span aria-hidden="true" className="mx-1 h-4 w-px bg-code-line max-sm:hidden" />
                {/* On a phone the actions stand beside the search, and give their place to its arrows while
                    somebody searches. The second row has the line filters and the first error. */}
                <span aria-hidden="true" className="basis-full max-sm:order-2 sm:hidden" />

                <div
                    role="group"
                    aria-label="Show lines"
                    className="flex flex-wrap items-center gap-0.5 max-sm:order-3"
                >
                    {levels.map((item) => (
                        <button
                            key={item.key}
                            {...tools.item(item.key)}
                            type="button"
                            aria-pressed={level === item.key}
                            onClick={() => setLevel(item.key)}
                            disabled={item.key !== 'all' && item.key !== level && item.count + counted[item.key] === 0}
                            className="inline-flex h-8 items-center gap-1.5 rounded-md px-2 font-medium transition-colors duration-100 max-[359px]:px-1.5 hover:bg-code-line hover:text-code-fg disabled:pointer-events-none disabled:opacity-45 aria-pressed:bg-code-line aria-pressed:text-code-fg pointer-coarse:h-9"
                        >
                            <span className="trim-text">{item.label}</span>
                            <span
                                className={cn(
                                    'trim-text nums font-normal',
                                    item.key === 'err' && item.count > 0 && 'text-danger-fg',
                                    item.key === 'warn' && item.count > 0 && 'text-attention-fg',
                                )}
                            >
                                {item.count}
                            </span>
                        </button>
                    ))}
                </div>

                {pick && (
                    <button
                        type="button"
                        {...tools.item('pick')}
                        onClick={() => {
                            pick.clear();
                            scroller.current?.focus({ preventScroll: true });
                        }}
                        aria-label={`Show all lines again, not only ${pick.label}`}
                        className="inline-flex h-8 max-w-full min-w-0 items-center gap-1.5 rounded-md border border-accent-line bg-accent-muted px-2 font-medium text-code-fg transition-colors duration-100 hover:border-accent-fg max-sm:order-4 sm:max-w-64 pointer-coarse:h-9"
                    >
                        <X size={12} aria-hidden="true" className="shrink-0 text-accent-fg" />
                        <span title={pick.label} className="nums -my-1 truncate py-1">
                            {pick.label}
                        </span>
                    </button>
                )}

                <div className="ml-auto flex flex-wrap items-center justify-end gap-0.5 max-sm:contents">
                    {firstError !== null && !pick && (
                        <button
                            type="button"
                            {...tools.item('first-error')}
                            onClick={() => goToLines({ from: firstError, to: firstError })}
                            className="inline-flex h-8 items-center gap-1 rounded-md px-2 font-medium text-danger-fg transition-colors duration-100 hover:bg-code-line max-sm:order-3 max-sm:ml-auto max-[359px]:px-1 pointer-coarse:h-9"
                        >
                            {errorLine ? 'The error' : 'First error'}
                            <span className="nums font-normal max-sm:sr-only">· line {firstError}</span>
                        </button>
                    )}
                    <button
                        type="button"
                        {...tools.item('wrap')}
                        aria-pressed={wrapped}
                        disabled={virtual}
                        onClick={() => setWrap(wrapped ? 'off' : 'on')}
                        aria-label="Wrap long lines"
                        title={virtual ? 'Wrapping is off for logs this long' : 'Wrap long lines'}
                        className={cn(toolButton, 'max-sm:order-1', q && 'max-sm:hidden')}
                    >
                        <WrapText size={15} aria-hidden="true" />
                    </button>
                    <button
                        type="button"
                        {...tools.item('times')}
                        aria-pressed={showTime}
                        onClick={() => setTimes(showTime ? 'off' : 'on')}
                        aria-label="Show times"
                        title="Show times"
                        className={cn(toolButton, 'max-sm:hidden')}
                    >
                        <Clock size={14} aria-hidden="true" />
                    </button>
                    <button
                        type="button"
                        {...tools.item('copy')}
                        onClick={copy}
                        aria-label={hasSelection ? 'Copy the selected text' : 'Copy the whole log'}
                        title={hasSelection ? 'Copy selection' : 'Copy all'}
                        className={cn(toolButton, 'max-sm:order-1', q && 'max-sm:hidden')}
                    >
                        {copied ? (
                            <Check size={14} strokeWidth={2} aria-hidden="true" className="text-success-fg" />
                        ) : (
                            <Copy size={14} aria-hidden="true" />
                        )}
                    </button>
                    <button
                        type="button"
                        {...tools.item('download')}
                        onClick={() => download(fileName, asText(all))}
                        aria-label={`Download ${fileName}`}
                        title={`Download ${fileName}`}
                        className={cn(toolButton, 'max-sm:order-1', q && 'max-sm:hidden')}
                    >
                        <Download size={14} aria-hidden="true" />
                    </button>
                    <span role="status" className="sr-only">
                        {copied === 'all'
                            ? 'Copied the whole log'
                            : copied === 'selection'
                              ? 'Copied the selection'
                              : ''}
                    </span>
                </div>
            </div>

            <div
                ref={scroller}
                onScroll={onScroll}
                tabIndex={0}
                role="region"
                aria-label={`${label}, scrollable`}
                className="focus-inset max-h-[min(560px,70vh)] min-h-0 overflow-auto font-mono text-[12.5px] leading-[22px]"
            >
                {lines.length === 0 ? (
                    <p className="px-4 py-5 text-code-muted">{live ? 'Waiting for the first line…' : 'No output.'}</p>
                ) : rows.length === 0 ? (
                    <p className="px-4 py-5 font-sans text-[13px] text-code-muted">
                        No {level === 'err' ? 'errors' : level === 'warn' ? 'warnings' : 'lines'} in this{' '}
                        {pick ? 'part' : 'log'}.{' '}
                        <button
                            type="button"
                            onClick={() => {
                                setLevel('all');
                                if (level === 'all') pick?.clear();
                            }}
                            className="text-code-fg underline"
                        >
                            Show all lines
                        </button>
                    </p>
                ) : (
                    <div
                        role="log"
                        aria-label={label}
                        // Spoken in batches instead of line by line.
                        aria-live="off"
                        // Clipped, so that rows on their way up don't add to the scroll height.
                        className={cn('relative overflow-y-clip py-2', !wrapped && 'w-max min-w-full')}
                        style={virtual ? { height: rows.length * rowHeight + 16 } : undefined}
                    >
                        <div ref={glide}>
                            <div
                                ref={rowsBox}
                                style={virtual ? { transform: `translateY(${start * rowHeight}px)` } : undefined}
                            >
                                {shown.map((row, offset) => renderRow(row, start + offset))}
                            </div>
                        </div>
                    </div>
                )}
            </div>

            {held !== null && waiting > 0 && (
                <div className="pointer-events-none absolute inset-x-0 bottom-3 flex justify-center">
                    <NewPill
                        count={waiting}
                        noun={pluralWord(waiting, 'line')}
                        to="bottom"
                        onClick={resume}
                        className="pointer-events-auto"
                    />
                </div>
            )}
        </div>
    );
});

/** The first row that is whole on the screen of a log, and how far it is below the top. */
function firstInView(box: HTMLElement | null, rows: HTMLElement | null) {
    if (!box || !rows) return null;
    const top = box.getBoundingClientRect().top + box.clientTop;
    let low = 0;
    let high = rows.children.length;
    while (low < high) {
        const middle = (low + high) >> 1;
        if (rows.children[middle].getBoundingClientRect().top < top) low = middle + 1;
        else high = middle;
    }
    const row = rows.children[low] as HTMLElement | undefined;
    return row ? { line: Number(row.dataset.line), offset: row.getBoundingClientRect().top - top } : null;
}
