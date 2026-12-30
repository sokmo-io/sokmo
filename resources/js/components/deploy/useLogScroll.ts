import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';

import { useLiveHold } from '@/hooks/useLiveHold';
import { announce } from '@/lib/announce';
import { plural } from '@/lib/format';
import { canMove, EASE_OUT } from '@/lib/motion';
import type { LogLine } from '@/types/models';

import { lineIndex, lineNumber, parseLineHash, type Row } from './logLines';
import type { Level, LogPick } from './useLogFilter';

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
const GLIDE_MS = 400;
/** New lines are spoken together, at most this often. */
const SPEAK_EVERY = 10_000;

function rowHas(row: Row, index: number): boolean {
    return row.type === 'line' ? row.index === index : row.indices.includes(index);
}

/** Keeps virtual rows as tall as the line links on the current screen. */
export function useLogRowHeight() {
    return useSyncExternalStore(
        watchRowHeight,
        () => (window.matchMedia(TOUCH_ROWS).matches ? 44 : 22),
        () => 22,
    );
}

interface TailOptions {
    live: boolean;
    startAtEnd: boolean;
    quiet: boolean;
    onHold?: (held: boolean) => void;
}

/** Holds new lines outside the visible log while the reader is away from the live end. */
export function useLogTail(all: LogLine[], { live, startAtEnd, quiet, onHold }: TailOptions) {
    const scrollerRef = useRef<HTMLDivElement>(null);
    const pendingScrollRef = useRef<{ line: number; page: boolean } | null>(null);
    const lastNumber = lineNumber(all, all.length - 1);
    /** Whether the box is at its end, as of the last scroll. */
    const pinned = useRef(startAtEnd);
    function atEnd() {
        const box = scrollerRef.current;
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
    useEffect(() => onHold?.(held !== null), [held !== null, onHold]);

    function resume() {
        pinned.current = true;
        release();
        // The pill goes away under the pointer or the focus.
        scrollerRef.current?.focus({ preventScroll: true });
    }

    return {
        all,
        lines,
        live,
        quiet,
        startAtEnd,
        lastNumber,
        following,
        held,
        check,
        release,
        resume,
        pinned,
        atEnd,
        scrollerRef,
        pendingScrollRef,
    };
}

/** Keeps the reader’s place as rows change, follows the live end and handles line jumps. */
export function useLogScroll(
    feed: ReturnType<typeof useLogTail>,
    rows: Row[],
    rowHeight: number,
    pick: LogPick | null,
    setLevel: (level: Level) => void,
) {
    const { all, lines, live, quiet, lastNumber, following, check, pinned, atEnd, scrollerRef, pendingScrollRef } =
        feed;
    const [scrollTop, setScrollTop] = useState(0);
    const root = useRef<HTMLDivElement>(null);
    const stopBringing = useRef<(() => void) | null>(null);
    const glide = useRef<HTMLDivElement>(null);
    const rowsBox = useRef<HTMLDivElement>(null);
    const virtual = rows.length > VIRTUAL_AFTER;

    /** Where the row that holds `line` (a number) is in the box's content. */
    const placeOf = useCallback(
        (line: number) => {
            const box = scrollerRef.current;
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
        const box = scrollerRef.current;
        if (!box) return;
        box.scrollTop = top;
        if (virtual) setScrollTop(box.scrollTop);
    }

    /** Scrolls the box so the row holding `line` (1-based) sits near its top; optionally brings the box on screen. */
    function scrollToLine(line: number, page: boolean, center = false) {
        const box = scrollerRef.current;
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

    // What someone reads stays where it is on the screen when lines are added above it or the rows change size.
    const reading = useRef<{ lines: LogLine[]; line: number; offset: number } | null>(null);
    if (reading.current?.lines !== lines) {
        const line = following && pinned.current ? null : firstInView(scrollerRef.current, rowsBox.current);
        reading.current = { lines, line: line?.line ?? -1, offset: line?.offset ?? 0 };
    }
    useLayoutEffect(() => {
        const kept = reading.current;
        const place = kept && kept.line !== -1 ? placeOf(kept.line) : null;
        const box = scrollerRef.current;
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
        const box = scrollerRef.current;
        if (!box || !following || pendingScrollRef.current) return;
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
        const box = scrollerRef.current;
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
        if (pendingScrollRef.current) return;
        scrollBox(pick ? 0 : (scrollerRef.current?.scrollHeight ?? 0));
        atEnd();
        check();
    }, [pick]);

    useEffect(() => () => stopBringing.current?.(), []);

    // Runs after the rows a scroll needs are on the page.
    useLayoutEffect(() => {
        const pending = pendingScrollRef.current;
        if (pending) {
            pendingScrollRef.current = null;
            scrollToLine(pending.line, pending.page);
        }
    });

    function onScroll() {
        const box = scrollerRef.current;
        if (!box) {
            return;
        }
        if (virtual) {
            setScrollTop(box.scrollTop);
        }
        atEnd();
        check();
    }

    return {
        root,
        scrollerRef,
        glide,
        rowsBox,
        virtual,
        scrollToLine,
        scrollBox,
        onScroll,
        scrollTop,
        rowHeight,
        rows,
        startAtEnd: feed.startAtEnd,
    };
}

/** Opens a tail at its end and measures which rows fit in the viewport. */
export function useLogViewport({
    startAtEnd,
    scrollerRef,
    scrollBox,
    scrollTop,
    rowHeight,
    rows,
    virtual,
}: ReturnType<typeof useLogScroll>) {
    const [viewHeight, setViewHeight] = useState(560);
    // A tail opens at its newest line, unless the address points at one.
    useLayoutEffect(() => {
        if (startAtEnd && !parseLineHash(window.location.hash)) {
            scrollBox(scrollerRef.current?.scrollHeight ?? 0);
        }
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, []);

    useEffect(() => {
        const box = scrollerRef.current;
        if (!box) {
            return;
        }
        const observer = new ResizeObserver(() => setViewHeight(box.clientHeight));
        observer.observe(box);
        return () => observer.disconnect();
    }, []);

    const start = virtual ? Math.max(0, Math.floor(scrollTop / rowHeight) - OVERSCAN) : 0;
    const end = virtual
        ? Math.min(rows.length, Math.ceil((scrollTop + viewHeight) / rowHeight) + OVERSCAN)
        : rows.length;
    const shown = rows.slice(start, end);
    return { start, shown };
}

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
