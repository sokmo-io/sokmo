import { panelJson } from '@/lib/panelHttp';
import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Roll } from '@/components/charts';
import { parseLineHash } from '@/components/deploy/LogViewer';
import { Banner } from '@/components/FormAlert';
import { Pause, Play } from '@/components/icons';
import { LogReader } from '@/components/logs/LogReader';
import { LogTrouble } from '@/components/logs/LogTrouble';
import { Tip } from '@/components/Tip';
import { useLogStream } from '@/hooks/useLogStream';
import { useRoomy } from '@/hooks/useWide';
import { useRovingFocus } from '@/hooks/useRovingFocus';
import { cn } from '@/lib/cn';
import { plural } from '@/lib/format';
import type { LogMark } from '@/lib/logDigest';
import { logKind } from '@/lib/logKind';
import type { StreamState } from '@/lib/logStream';
import type { LogLine } from '@/types/models';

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

interface LogsProps {
    siteId: string;
    name: string;
    /** In front of the site's own processes, such as a choice of another log. */
    lead?: ReactNode;
    /** When a deploy went live. */
    marks?: LogMark[];
    /** The page of its server, for when that does not answer. */
    server?: string;
}

export function LogsPanel({
    source: requested,
    onSourceChange,
    streams,
    ...props
}: LogsProps & {
    source: string;
    onSourceChange: (next: Source) => void;
    /** The server's agent can follow a log. Without it the page asks again and again. */
    streams: boolean;
}) {
    const source = requested === 'worker' || requested === 'scheduler' ? requested : 'web';
    const picker = <SourcePicker {...{ source, onSourceChange }} />;
    const missing = `No ${source} unit is installed for this site.`;
    return (
        <section aria-label="Application logs" className="flex w-full min-w-0 flex-col gap-3.5">
            {streams ? (
                <StreamView
                    key={source}
                    base={`/sites/${props.siteId}`}
                    name={props.name}
                    source={source}
                    label={sources[source]}
                    missing={missing}
                    lead={props.lead}
                    marks={props.marks}
                    server={props.server}
                    picker={picker}
                />
            ) : (
                <JournalView key={source} {...props} source={source} missing={missing} picker={picker} />
            )}
        </section>
    );
}

function SourcePicker({ source, onSourceChange }: { source: Source; onSourceChange: (next: Source) => void }) {
    const { row, item } = useRovingFocus(source);
    return (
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
                    className="tap-compact focus-inset trim-text h-[26px] rounded-md px-3 text-xs font-medium whitespace-nowrap text-fg-muted hover:text-fg aria-pressed:bg-raised aria-pressed:text-fg aria-pressed:shadow-sm max-sm:flex-auto max-sm:px-1.5 pointer-coarse:h-[30px]"
                    onClick={() => {
                        if (source !== key) forgetLine();
                        onSourceChange(key);
                    }}
                >
                    {sources[key]}
                </button>
            ))}
        </div>
    );
}

/** A line in the address belongs to the log that is open. */
export function forgetLine() {
    if (parseLineHash(location.hash)) {
        history.replaceState(history.state, '', location.pathname + location.search);
    }
}

/** What is chosen, and at the end how the log arrives. A `lead` has a line of its own where both do not fit. */
function Bar({ lead, picker, children }: { lead?: ReactNode; picker?: ReactNode; children: ReactNode }) {
    return (
        <div className={cn('flex items-center justify-between gap-2', Boolean(lead) && 'max-sm:flex-wrap')}>
            {lead}
            {picker}
            {children}
        </div>
    );
}

const liveButton =
    'tap-compact focus-inset inline-flex h-8 shrink-0 items-center gap-1.5 rounded-md border px-2.5 text-xs font-medium hover:text-fg pointer-coarse:h-9';
const quietButton = 'border-line text-fg-muted';

/** A dot that breathes while new lines stream in. */
function LiveDot({ colour }: { colour: 'live' | 'waiting' | 'off' }) {
    const colours = {
        live: 'live-dot bg-success-fg text-success-fg',
        waiting: 'bg-attention-fg',
        off: 'bg-fg-subtle',
    };
    return <span aria-hidden="true" className={cn('size-1.5 rounded-full', colours[colour])} />;
}

/** The state in a word, and what there is to say about it. */
const states: Record<StreamState, { word: string; text?: string; action?: string }> = {
    opening: { word: 'Opening' },
    live: { word: 'Live' },
    reconnecting: { word: 'Offline', text: 'The connection to the panel is lost. Reconnecting…' },
    silent: { word: 'No answer', text: 'The server does not answer. Trying again…' },
    unreadable: { word: 'No answer', text: 'The server could not read this log. Trying again…' },
    missing: { word: 'Waiting' },
    stopped: { word: 'Stopped', text: 'Stopped after 30 minutes without use.', action: 'Continue' },
    'signed-out': { word: 'Stopped', text: 'You are signed out. Reload the page to sign in again.' },
    access: { word: 'Stopped', text: 'You can no longer read this log.' },
    removed: { word: 'Stopped', text: 'This site was removed.' },
    agent: { word: 'Stopped', text: 'This server’s agent is too old for live logs. Reload the page.' },
    'limit-logs': {
        word: 'Stopped',
        text: 'The panel cannot follow more logs. Close another one first.',
        action: 'Try again',
    },
    'limit-person': {
        word: 'Stopped',
        text: 'You have too many logs open. Close another one first.',
        action: 'Try again',
    },
};

const gaps = {
    gone: 'Older lines are gone from the server. Showing the newest.',
    behind: 'Too many lines came in the meantime. Showing the newest.',
};

interface StreamProps {
    /** The page of the site or the server, such as `/sites/{id}`. */
    base: string;
    name: string;
    source: string;
    label: string;
    /** Says that there is no such process. */
    missing: string;
    place?: 'site' | 'server';
    lead?: ReactNode;
    picker?: ReactNode;
    marks?: LogMark[];
    server?: string;
}

export function StreamView({
    base,
    name,
    source,
    label,
    missing,
    place = 'site',
    lead,
    picker,
    marks,
    server,
}: StreamProps) {
    const [paused, setPaused] = useState(false);
    const log = useLogStream(base, source, paused);
    const { state, lines, waiting } = log;
    const { word } = states[state];
    // Without lines the step stands with its reason, in the place of the log.
    const action = lines.length > 0 ? states[state].action : undefined;
    const text = state === 'removed' ? `This ${place} was removed.` : states[state].text;
    const over = word === 'Stopped';
    const troubled = !over && text !== undefined;
    const live = !paused && word === 'Live';
    const said =
        text ??
        (paused
            ? waiting > 0
                ? `Paused. ${plural(waiting, 'new line')} ${waiting === 1 ? 'waits' : 'wait'}.`
                : 'Paused. New lines wait here.'
            : log.gap && gaps[log.gap]);
    const hint = over ? null : paused ? 'Show new lines' : 'Pause new lines';
    const shown = over ? (action ?? word) : paused ? 'Paused' : word;
    const Act = over || paused ? Play : Pause;

    const button = (
        <button
            type="button"
            aria-label={hint ? `${shown}. ${hint}` : shown}
            disabled={over && !action}
            onClick={() => (over ? log.resume() : setPaused(!paused))}
            className={cn(
                liveButton,
                // One width for every state, so that nothing beside it moves.
                'w-[116px] disabled:opacity-60',
                live
                    ? 'border-success-line text-success-fg'
                    : over && action
                      ? 'border-line-strong text-fg'
                      : quietButton,
            )}
        >
            {!over && <LiveDot colour={live ? 'live' : troubled ? 'waiting' : 'off'} />}
            <span className="trim-text">{shown}</span>
            {(!over || action) && <Act aria-hidden="true" className="ml-auto size-3.5 text-fg-subtle" />}
        </button>
    );
    const saying = (className: string) => (
        <span role="status" className={cn('text-xs', troubled ? 'text-attention-fg' : 'text-fg-muted', className)}>
            {said}
        </span>
    );
    return (
        <>
            <Bar lead={lead} picker={picker}>
                <div className="flex min-w-0 items-center gap-3 sm:ml-auto">
                    {lines.length > 0 && saying('-my-1 hidden truncate py-1 lg:block')}
                    {hint ? <Tip text={hint}>{button}</Tip> : button}
                </div>
            </Bar>
            {lines.length > 0 ? (
                <LogReader
                    lines={lines}
                    label={`${label} log`}
                    live={live}
                    onHold={log.onHold}
                    startAtEnd
                    marks={marks}
                    // oxlint-disable-next-line react/purity -- only the day in the name of a download
                    fileName={`${name}-${source}-${new Date().toISOString().slice(0, 10)}.log`}
                    className="w-full"
                />
            ) : text ? (
                <LogTrouble state={state} place={place} server={server} onAgain={log.resume} />
            ) : (
                <p role="status" className="card-face px-4 py-8 text-center text-ui text-code-muted">
                    {state === 'opening' ? 'Reading logs…' : state === 'missing' ? missing : 'No log lines yet'}
                </p>
            )}
            {/* Under the log, so that nothing here moves the lines. */}
            <div className="flex min-h-8 flex-wrap items-center justify-between gap-x-4 gap-y-2 text-xs text-fg-muted">
                <span className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1">
                    {lines.length > 0 && (
                        <span className="nums">
                            <Roll value={lines.length} text={plural(lines.length, 'line')} />
                        </span>
                    )}
                    {log.skipped > 0 && <span className="nums">{plural(log.skipped, 'line')} skipped</span>}
                    {lines.length > 0 && saying('lg:hidden')}
                </span>
                {log.more && (
                    <span className="flex items-center gap-2">
                        {log.failed && (
                            <span role="alert" className="text-danger-fg">
                                Couldn’t read older lines.
                            </span>
                        )}
                        <Button size="sm" loading={log.loading} onClick={() => void log.loadOlder()}>
                            Load more
                        </Button>
                    </span>
                )}
            </div>
        </>
    );
}

/** For servers whose agent cannot follow a log yet: a new read every 3 seconds while Live is on. */
function JournalView({
    siteId,
    name,
    source,
    missing: missingText,
    lead,
    picker,
    marks,
    server,
}: LogsProps & { source: Source; missing: string; picker: ReactNode }) {
    const [live, setLive] = useState(false);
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
                    url: `/sites/${siteId}/logs/lines?${params}`,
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

    const roomy = useRoomy();
    const retry = (
        <Button size="sm" onClick={() => void read(Math.max(pageSize, lines.length))}>
            Retry
        </Button>
    );

    return (
        <>
            <Bar lead={lead} picker={picker}>
                <button
                    type="button"
                    aria-pressed={live}
                    onClick={() => setLive(!live)}
                    className={cn(
                        liveButton,
                        quietButton,
                        'sm:ml-auto',
                        'aria-pressed:border-success-line aria-pressed:text-success-fg',
                    )}
                >
                    <LiveDot colour={live ? 'live' : 'off'} />
                    <span className="trim-text">Live</span>
                </button>
            </Bar>
            {lines.length > 0 ? (
                <>
                    <LogReader
                        lines={lines}
                        label={`${sources[source]} log`}
                        live={live}
                        onHold={onHold}
                        startAtEnd
                        marks={marks}
                        // oxlint-disable-next-line react/purity -- only the day in the name of a download
                        fileName={`${name}-${source}-${new Date().toISOString().slice(0, 10)}.log`}
                        className="w-full"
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
                    <p role="status" className="card-face px-4 py-8 text-center text-ui text-code-muted">
                        {busy ? 'Reading logs…' : missing ? missingText : 'No log lines yet'}
                    </p>
                )
            )}
            {error && lines.length === 0 && (
                <LogTrouble state="unread" server={server} busy={busy} onAgain={() => void read(pageSize)} />
            )}
            {/* Under the log, so that a failed read does not move the lines. */}
            {error &&
                lines.length > 0 &&
                (roomy ? (
                    <div role="alert" className="flex flex-wrap items-center gap-2 text-ui text-danger-fg">
                        {error}
                        {retry}
                    </div>
                ) : (
                    <Banner role="alert" tone="danger" actions={retry}>
                        {error}
                    </Banner>
                ))}
        </>
    );
}
