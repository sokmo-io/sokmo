import { useCallback, useEffect, useRef, useState } from 'react';

import { plural } from '@/lib/format';
import { followLog, type StreamBatch, type StreamLine, type StreamState } from '@/lib/logStream';
import { lineKind } from '@/lib/logKind';
import { skippedText } from '@/lib/logMessage';
import { panelJson } from '@/lib/panelHttp';
import type { LogLine } from '@/types/models';

/** What the panel sends first. */
const PAGE_SIZE = 200;
/** What the page keeps, and how many lines wait while it is paused. */
export const MAX_LINES = 2000;
/** While someone reads further up nothing is taken off the top, up to this many lines. */
const MAX_HELD_LINES = 20_000;
/** Lines that come faster than this are shown together. */
const DRAW_EVERY = 250;

interface Lines {
    shown: LogLine[];
    /** Came while the page was paused. */
    waiting: LogLine[];
    /** Did not fit in `waiting`. */
    lost: number;
    /** All that never came here. The line that says so can be off the top already. */
    skipped: number;
}

const none: Lines = { shown: [], waiting: [], lost: 0, skipped: 0 };

const numberOf = (line?: LogLine) => line?.n ?? 0;

function skippedLine(skipped: number, before: Pick<LogLine, 't' | 'n'>): LogLine {
    return { t: before.t, n: before.n, kind: 'warn', msg: skippedText(plural(skipped, 'line')) };
}

/** Adds what came to the end of `lines`. The number of a line never changes. */
function append(lines: LogLine[], from: number, { lines: added, skipped }: Pick<StreamBatch, 'lines' | 'skipped'>) {
    let n = numberOf(lines.at(-1)) || from;
    const next = lines.slice();
    if (skipped > 0 && added[0]) next.push(skippedLine(skipped, { t: added[0].t, n: ++n }));
    for (const line of added) next.push({ t: line.t, msg: line.msg, kind: lineKind(line), n: ++n });
    return next;
}

/** Where `lines` start in `tail`, a longer read of the same log. */
function startIn(tail: StreamLine[], lines: LogLine[]) {
    const first = lines.slice(0, 5);
    return tail.findIndex((_, at) =>
        first.every((line, i) => at + i >= tail.length || (tail[at + i].t === line.t && tail[at + i].msg === line.msg)),
    );
}

/** @param base the page of the site or the server, such as `/sites/{id}` */
export function useLogStream(base: string, source: string, paused: boolean) {
    const [state, setState] = useState<StreamState>('opening');
    const [lines, setLines] = useState(none);
    const [gap, setGap] = useState<StreamBatch['start']>(null);
    const [more, setMore] = useState(false);
    const [loading, setLoading] = useState(false);
    const [failed, setFailed] = useState(false);
    const follow = useRef<ReturnType<typeof followLog>>(null);
    const request = useRef<AbortController>(null);
    const held = useRef(false);
    const onHold = useCallback((next: boolean) => void (held.current = next), []);
    const latest = useRef({ lines, paused });
    latest.current = { lines, paused };

    const loadOlder = useCallback(async () => {
        request.current?.abort();
        const controller = new AbortController();
        request.current = controller;
        setLoading(true);
        setFailed(false);
        const { shown, waiting } = latest.current.lines;
        // Some more than needed: new lines come in the meantime.
        const limit = Math.min(MAX_LINES, shown.length + waiting.length + PAGE_SIZE + 50);
        const params = new URLSearchParams({ source, lines: String(limit) });
        try {
            const tail = await panelJson<{ lines: StreamLine[] }>({
                method: 'get',
                url: `${base}/logs/lines?${params}`,
                signal: controller.signal,
            });
            if (controller.signal.aborted) return;
            setMore(tail.lines.length >= limit && limit < MAX_LINES);
            setLines((lines) => {
                const first = lines.shown[0];
                if (!first) return lines;
                const room = numberOf(first) - 1;
                const found = tail.lines.slice(0, Math.max(0, startIn(tail.lines, lines.shown)));
                const older = found.slice(Math.max(0, found.length - room));
                const numbered = older.map((line, i): LogLine => ({
                    t: line.t,
                    msg: line.msg,
                    kind: lineKind(line),
                    n: room + 1 - older.length + i,
                }));
                return { ...lines, shown: numbered.concat(lines.shown) };
            });
        } catch {
            if (!controller.signal.aborted) setFailed(true);
        } finally {
            if (request.current === controller) {
                request.current = null;
                setLoading(false);
            }
        }
    }, [base, source]);

    useEffect(() => {
        let from: number | null = null;
        let batches: StreamBatch[] = [];
        let timer = 0;
        let drawn = 0;

        const draw = () => {
            timer = 0;
            drawn = Date.now();
            const added = batches;
            batches = [];
            // A new start makes everything before it old, also what waits.
            const start = added.findLastIndex((batch) => batch.start);
            if (start >= 0) setGap(added[start].start);
            setLines((lines) => {
                let { shown, waiting, lost, skipped } = lines;
                for (const [i, batch] of added.entries()) {
                    if (i < start) continue;
                    if (i === start) skipped = 0;
                    skipped += batch.skipped;
                    if (latest.current.paused && i !== start) {
                        waiting = append(waiting, numberOf(shown.at(-1)) || (from ?? 0), batch);
                        const over = Math.max(0, waiting.length - MAX_LINES);
                        waiting = waiting.slice(over);
                        lost += over;
                        skipped += over;
                    } else {
                        const last = Math.max(numberOf(shown.at(-1)), from ?? 0);
                        shown = append(i === start ? [] : shown, last, batch);
                        if (i === start) [waiting, lost] = [[], 0];
                        shown = shown.slice(held.current ? -MAX_HELD_LINES : -MAX_LINES);
                    }
                }
                return { shown, waiting, lost, skipped };
            });
        };

        follow.current = followLog(`${base}/logs/stream?source=${source}`, {
            onState: setState,
            onOpen: (waiting, partial) => {
                if (from !== null) return;
                const all = waiting < PAGE_SIZE && !partial;
                // Room for the numbers of older lines.
                from = all ? 0 : MAX_LINES;
                setMore(!all);
            },
            onLines: (batch) => {
                batches.push(batch);
                timer ||= window.setTimeout(draw, Math.max(0, drawn + DRAW_EVERY - Date.now()));
            },
        });
        return () => {
            window.clearTimeout(timer);
            follow.current?.end();
            request.current?.abort();
        };
    }, [base, source]);

    useEffect(() => {
        if (paused) return;
        setLines((lines) => {
            const { shown, waiting, lost } = lines;
            if (!waiting.length) return lines;
            const first = lost > 0 ? [skippedLine(lost, { t: waiting[0].t, n: numberOf(waiting[0]) - 1 })] : [];
            return { ...none, skipped: lines.skipped, shown: shown.concat(first, waiting).slice(-MAX_LINES) };
        });
    }, [paused]);

    return {
        state,
        lines: lines.shown,
        waiting: lines.waiting.length + lines.lost,
        skipped: lines.skipped,
        gap,
        more: more && lines.shown.length > 0 && lines.shown.length < MAX_LINES,
        loading,
        failed,
        loadOlder,
        onHold,
        resume: useCallback(() => follow.current?.resume(), []),
    };
}
