import { panelJson } from '@/lib/panelHttp';
import { useCallback, useEffect, useRef, useState } from 'react';

import { Button } from '@/components/Button';
import { Roll } from '@/components/charts';
import { LogViewer, parseLineHash } from '@/components/deploy/LogViewer';
import { useRovingFocus } from '@/hooks/useRovingFocus';
import { plural } from '@/lib/format';
import type { LogKind, LogLine } from '@/types/models';

const sources = { web: 'Web', worker: 'Worker', scheduler: 'Scheduler' };
type Source = keyof typeof sources;
const pageSize = 200;
const maxLines = 2000;
/** While someone reads further up nothing is taken off the top, up to this many lines. */
const maxHeldLines = 20_000;

interface Journal {
    lines: Pick<LogLine, 't' | 'msg'>[];
    cursor: string | null;
    missing: boolean;
}

function logKind(message: string): LogKind {
    const text = message.replace(/^@\d+ /, '').trim();
    // Laravel's tracing and slog text formats, plus their JSON channels.
    const structured = /(?:^|\s)level=(\w+)|"level"\s*:\s*"(\w+)"/i.exec(text);
    const plain = /^(?:\d{4}-\d\d-\d\dT\S+\s+)?\[?(\w+)\b/.exec(text);
    const name = (structured?.[1] ?? structured?.[2] ?? plain?.[1])?.toLowerCase();
    if (name === 'warn' || name === 'warning') return 'warn';
    if (name === 'error' || name === 'fatal') return 'err';
    if (name === 'info' || name === 'debug' || name === 'trace') return 'info';
    if (
        /\b(?:error|err|fatal|panic|panicked|exception|stack (?:back)?trace)\b|^(?:goroutine \d+ |at |#?\d+: |.*\.(?:go|rs):\d+)/i.test(
            text,
        )
    ) {
        return 'err';
    }
    if (/\bwarn(?:ing)?\b/i.test(text)) return 'warn';
    return 'info';
}

interface LogsProps {
    siteId: string;
    name: string;
}

export function LogsPanel({
    siteId,
    name,
    source: requested,
    onSourceChange,
}: LogsProps & { source: string; onSourceChange: (next: Source) => void }) {
    const source = requested === 'worker' || requested === 'scheduler' ? requested : 'web';
    const [live, setLive] = useState(false);
    const { row, item } = useRovingFocus(source);
    return (
        <section aria-label="Application logs" className="flex w-full min-w-0 flex-col gap-3">
            <div className="flex items-center justify-between gap-2">
                <div
                    {...row}
                    role="toolbar"
                    aria-label="Log source"
                    className="flex min-w-0 gap-0.5 rounded-lg border border-line bg-sunken p-0.5 max-sm:flex-1"
                >
                    {(Object.keys(sources) as Source[]).map((key) => (
                        <button
                            key={key}
                            {...item(key)}
                            type="button"
                            aria-pressed={source === key}
                            className="tap-compact focus-inset trim-text h-[26px] rounded-md px-3 text-xs font-medium text-fg-muted hover:text-fg aria-pressed:bg-raised aria-pressed:text-fg aria-pressed:shadow-sm max-sm:flex-auto pointer-coarse:h-[30px]"
                            onClick={() => {
                                if (source !== key && parseLineHash(location.hash)) {
                                    history.replaceState(history.state, '', location.pathname + location.search);
                                }
                                onSourceChange(key);
                            }}
                        >
                            {sources[key]}
                        </button>
                    ))}
                </div>
                {/* A quiet toggle, not a primary button: a dot that breathes while new lines stream in. */}
                <button
                    type="button"
                    aria-pressed={live}
                    onClick={() => setLive(!live)}
                    className="tap-compact focus-inset inline-flex h-8 shrink-0 items-center gap-1.5 rounded-md border border-line px-2.5 text-xs font-medium text-fg-muted hover:text-fg aria-pressed:border-success-line aria-pressed:text-success-fg pointer-coarse:h-9"
                >
                    <span
                        aria-hidden="true"
                        className={
                            live
                                ? 'live-dot size-1.5 rounded-full bg-success-fg text-success-fg'
                                : 'size-1.5 rounded-full bg-fg-subtle'
                        }
                    />
                    <span className="trim-text">Live</span>
                </button>
            </div>
            <JournalView key={source} siteId={siteId} name={name} source={source} live={live} />
        </section>
    );
}

function JournalView({ siteId, name, source, live }: LogsProps & { source: Source; live: boolean }) {
    const [lines, setLines] = useState<LogLine[]>([]);
    const [missing, setMissing] = useState(false);
    const [busy, setBusy] = useState(true);
    const [error, setError] = useState('');
    const [more, setMore] = useState(false);
    const cursor = useRef<string | null>(null);
    const request = useRef<AbortController | null>(null);
    const poll = useRef<AbortController | null>(null);
    const held = useRef(false);
    const onHold = useCallback((next: boolean) => void (held.current = next), []);

    const read = useCallback(
        async (limit: number, append = false) => {
            if (append && (request.current || document.hidden)) return;
            request.current?.abort();
            const controller = new AbortController();
            request.current = controller;
            if (append) poll.current = controller;
            else setBusy(true);
            const params = new URLSearchParams({ source, lines: String(limit) });
            if (append && cursor.current) params.set('since', cursor.current);
            try {
                const data = await panelJson<Journal>({
                    method: 'get',
                    url: `/sites/${siteId}/logs?${params}`,
                    signal: controller.signal,
                });
                if (controller.signal.aborted) return;
                setError('');
                setMissing(data.missing);
                if (!append) setMore(data.lines.length >= limit);
                const sameTail = cursor.current !== null && cursor.current === data.cursor;
                cursor.current = data.cursor ?? (append ? cursor.current : null);
                if (append && !data.lines.length) return;
                const batch = data.lines.map((line) => ({ ...line, kind: logKind(line.msg) }));
                setLines((previous) => {
                    const last = previous.at(-1);
                    // Reserve numbers for older lines and anchor a larger tail even if new messages arrived.
                    let start = batch.length >= limit ? maxLines - batch.length : 0;
                    if (append) {
                        start = last?.n ?? 0;
                    } else if (last?.n) {
                        const anchor = sameTail
                            ? batch.length - 1
                            : batch.findLastIndex((line) => line.t === last.t && line.msg === last.msg);
                        start = anchor < 0 ? last.n : last.n - anchor - 1;
                    }
                    const numbered = batch.map((line, i) => ({ ...line, n: start + i + 1 }));
                    return append
                        ? previous.concat(numbered).slice(held.current ? -maxHeldLines : -maxLines)
                        : numbered;
                });
            } catch {
                if (!controller.signal.aborted)
                    setError('Couldn’t read the journal. Check the server connection and agent version.');
            } finally {
                if (request.current === controller) request.current = null;
                if (poll.current === controller) poll.current = null;
                if (!append && !controller.signal.aborted) setBusy(false);
            }
        },
        [siteId, source],
    );

    useEffect(() => {
        void read(pageSize);
        return () => request.current?.abort();
    }, [read]);

    useEffect(() => {
        if (!live) return;
        const timer = window.setInterval(() => void read(maxLines, true), 3000);
        return () => {
            window.clearInterval(timer);
            poll.current?.abort();
        };
    }, [live, read]);

    return (
        <>
            {lines.length > 0 ? (
                <>
                    <LogViewer
                        lines={lines}
                        label={`${sources[source]} log`}
                        live={live}
                        onHold={onHold}
                        startAtEnd
                        fileName={`${name}-${source}-${new Date().toISOString().slice(0, 10)}.log`}
                        className="w-full border border-code-line"
                    />
                    <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-fg-muted">
                        <span className="nums">
                            <Roll value={lines.length} text={plural(lines.length, 'line')} />
                        </span>
                        {more && lines.length < maxLines && (
                            <Button
                                size="sm"
                                loading={busy}
                                onClick={() => void read(Math.min(maxLines, lines.length + pageSize))}
                            >
                                Load more
                            </Button>
                        )}
                    </div>
                </>
            ) : (
                !error && (
                    <p
                        role="status"
                        className="rounded-lg border border-code-line bg-code px-4 py-8 text-center text-ui text-code-muted"
                    >
                        {busy
                            ? 'Reading logs…'
                            : missing
                              ? `No ${source} unit is installed for this site.`
                              : 'No log lines yet'}
                    </p>
                )
            )}
            {/* Under the log, so that a failed read does not move the lines. */}
            {error && (
                <div role="alert" className="flex flex-wrap items-center gap-2 text-ui text-danger-fg">
                    {error}
                    <Button size="sm" onClick={() => void read(Math.max(pageSize, lines.length))}>
                        Retry
                    </Button>
                </div>
            )}
        </>
    );
}
