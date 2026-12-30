import { Check, ChevronDown, ChevronUp, Clock, Copy, Download, Search, WrapText, X } from '@/components/icons';
import {
    memo,
    useCallback,
    useEffect,
    useMemo,
    useRef,
    useState,
    type MouseEvent as ReactMouseEvent,
    type ReactNode,
    type RefObject,
} from 'react';

import { useCopy } from '@/components/Ident';
import { NewPill } from '@/components/NewPill';
import { usePersistentChoice } from '@/hooks/usePersistentChoice';
import { cn } from '@/lib/cn';
import { useRovingFocus } from '@/hooks/useRovingFocus';
import { formatClock, pluralWord } from '@/lib/format';
import { ariaKeys } from '@/lib/hotkeys';
import { sameKey } from '@/lib/logMessage';
import type { LogKind, LogLine } from '@/types/models';

import { goToLines, lineHash, lineNumber, LOG_LINES_EVENT, parseLineHash, type LineRange, type Row } from './logLines';
import { stripAnsi, tokensFor } from './logTokens';
import { useLogFilter, type Counts, type LogPick } from './useLogFilter';
import { useLogRowHeight, useLogScroll, useLogTail, useLogViewport } from './useLogScroll';
import { useLogMatchPosition, useLogSearch, useLogShortcut } from './useLogSearch';

export { goToLines, lineHash, lineIndex, lineNumber, LOG_LINES_EVENT, parseLineHash, type LineRange } from './logLines';
export type { LogPick } from './useLogFilter';

/*
 * The deploy log as a tool: search, level filter, linkable line numbers,
 * copy and download, wrap, follow while live, and runs of near-identical
 * lines folded into one row. Line numbers are 1-based everywhere a person
 * sees them (#L5); indices into `lines` are 0-based.
 */
const MIN_FOLD = 3;
/** Rows at the end are always laid out in full, so that following knows how tall the new ones are. */
const TAIL = 40;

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
            <ChevronUp size={12} aria-hidden="true" />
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

const toggleChoices = ['on', 'off'] as const;

const toolButton =
    'inline-flex size-8 shrink-0 items-center justify-center rounded-md text-code-muted transition-colors duration-100 hover:bg-code-line hover:text-code-fg disabled:pointer-events-none disabled:opacity-40 aria-pressed:bg-code-line aria-pressed:text-code-fg max-lg:size-11 pointer-coarse:size-11';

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

/** Selects linked lines and queues their scroll until the rows have opened. */
function useLogSelection(
    { held, release, pendingScrollRef }: ReturnType<typeof useLogTail>,
    showRange: (range: LineRange) => void,
) {
    const [selection, setSelection] = useState<LineRange | null>(null);
    const [anchor, setAnchor] = useState<number | null>(null);
    const showLines = useCallback(
        (range: LineRange) => {
            const clamped = { from: Math.max(1, range.from), to: Math.max(1, range.to) };
            setSelection(clamped);
            setAnchor(clamped.from);
            showRange(clamped);
            if (held !== null && clamped.from > held) release();
            pendingScrollRef.current = { line: clamped.from, page: true };
        },
        [showRange, held, release, pendingScrollRef],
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
    return { selection, onGutter };
}

/** Copies the reader’s text selection inside the log, or the whole log. */
function useLogCopy(scrollerRef: RefObject<HTMLDivElement | null>, all: LogLine[]) {
    const [hasSelection, setHasSelection] = useState(false);
    useEffect(() => {
        const onSelection = () => {
            const chosen = window.getSelection();
            setHasSelection(
                Boolean(
                    chosen &&
                    !chosen.isCollapsed &&
                    chosen.anchorNode &&
                    scrollerRef.current?.contains(chosen.anchorNode) &&
                    chosen.toString().trim(),
                ),
            );
        };
        document.addEventListener('selectionchange', onSelection);
        return () => document.removeEventListener('selectionchange', onSelection);
    }, []);

    const [copied, copyText] = useCopy(1500);
    function copy() {
        const chosen = hasSelection ? (window.getSelection()?.toString() ?? '') : asText(all);
        copyText(chosen, hasSelection ? 'selection' : 'all');
    }

    return { hasSelection, copied, copy };
}

/** Opens repeated lines for the current match, the selection or the reader’s own choice. */
function useLogRows(
    lines: LogLine[],
    indices: number[],
    current: { index: number } | null,
    selection: LineRange | null,
    pick: LogPick | null,
) {
    const [expanded, setExpanded] = useState<Set<number>>(() => new Set());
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

    return { rows, onToggle };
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
    const rowHeight = useLogRowHeight();
    const [wrap, setWrap] = usePersistentChoice('sokmo:log-wrap', toggleChoices, 'on');
    const [times, setTimes] = usePersistentChoice('sokmo:log-times', toggleChoices, 'on');
    const showTime = times === 'on';
    const all = useKeptLines(allLines);
    const feed = useLogTail(all, { live, startAtEnd, quiet, onHold });
    const { lines, held, resume } = feed;
    const { level, setLevel, levels, counted, indices, waiting, firstError, showRange } = useLogFilter(
        all,
        lines,
        pick,
        known,
        errorLine,
    );
    const tools = useRovingFocus(level);
    const find = useLogSearch(lines, indices);
    const { query, setQuery, search, q, current, matches, matchesPerLine, matchText, step, onSearchKey } = find;
    const { selection, onGutter } = useLogSelection(feed, showRange);

    const { rows, onToggle } = useLogRows(lines, indices, current, selection, pick);
    const scroll = useLogScroll(feed, rows, rowHeight, pick, setLevel);
    const { root, scrollerRef, glide, rowsBox, virtual, onScroll } = scroll;
    useLogMatchPosition(find, lines, level, pick?.id, scroll.scrollToLine);
    const { start, shown } = useLogViewport(scroll);
    const hotkeysOn = useLogShortcut(search);
    const wrapped = wrap === 'on' && !virtual;
    const digits = String(Math.max(lineNumber(lines, lines.length - 1), 1)).length;

    const { hasSelection, copied, copy } = useLogCopy(scrollerRef, all);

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
                        size={14}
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
                    <ChevronUp size={16} aria-hidden="true" />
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
                    <ChevronDown size={16} aria-hidden="true" />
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
                            scrollerRef.current?.focus({ preventScroll: true });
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
                        <WrapText size={16} aria-hidden="true" />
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
                            <Check size={14} aria-hidden="true" className="text-success-fg" />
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
                ref={scrollerRef}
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
