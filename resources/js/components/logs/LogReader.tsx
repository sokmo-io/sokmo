import { useCallback, useDeferredValue, useEffect, useMemo, useRef, useState } from 'react';

import { Banner } from '@/components/Banner';
import { Button } from '@/components/Button';
import { goToLines, LogViewer, type LogPick, type LogViewerProps } from '@/components/deploy/LogViewer';
import { announce } from '@/lib/announce';
import { plural } from '@/lib/format';
import {
    clockOf,
    digestOf,
    isLong,
    linesIn,
    newError,
    newsOf,
    shownMessage,
    type LogMark,
    type LogPart,
} from '@/lib/logDigest';
import { canMove } from '@/lib/motion';

import { SameMessages } from './SameMessages';
import { TimeStrip } from './TimeStrip';

const none: LogMark[] = [];

/** The log of a site or a server: what its lines say together, and the lines. A short or quiet log is only its lines. */
export function LogReader({
    lines,
    marks = none,
    onHold,
    ...viewer
}: Omit<LogViewerProps, 'counts' | 'pick'> & {
    /** The deploys that the page knows. */
    marks?: LogMark[];
}) {
    // New lines are drawn first. The summary follows as soon as the page has time for it.
    const seen = useDeferredValue(lines);
    const digest = useMemo(() => digestOf(seen), [seen]);
    const [part, setPart] = useState<LogPart | null>(null);
    const inside = useMemo(() => part && linesIn(part, seen, digest), [part, seen, digest]);
    const log = useRef<HTMLDivElement>(null);
    const clear = useCallback(() => setPart(null), []);

    const label = useMemo(() => {
        if (!part) return '';
        if (part.type === 'time') {
            const clock = clockOf(digest.span, (part.to - part.from) % 60_000 !== 0);
            return `${clock(part.from)} to ${clock(part.to)}`;
        }
        const kind = digest.kinds.find(({ key }) => key === part.key);
        return kind
            ? shownMessage(kind.messages)
                  .map(({ text }) => text)
                  .join('')
            : 'One message';
    }, [part, digest]);
    const pick = useMemo<LogPick | null>(() => {
        if (!part || !inside) return null;
        const id = part.type === 'message' ? part.key : `${part.from} ${part.to}`;
        return { id, only: inside.only, label, same: part.type === 'message', clear };
    }, [part, inside, label, clear]);
    const { total, errors, warnings } = digest;
    const counts = useMemo(
        () => inside?.counts ?? { all: total, warn: warnings, err: errors },
        [inside, total, warnings, errors],
    );

    // Nothing is taken off the top while somebody reads: further up, or a part that they picked.
    const picked = part !== null;
    const held = useRef(false);
    const hold = useCallback(
        (next: boolean) => {
            held.current = next;
            onHold?.(next || picked);
        },
        [onHold, picked],
    );
    useEffect(() => onHold?.(held.current || picked), [onHold, picked]);

    const show = useCallback(() => {
        const top = log.current?.getBoundingClientRect().top ?? 0;
        if (top < 0 || top > window.innerHeight * 0.6) {
            log.current?.scrollIntoView({ block: 'start', behavior: canMove() ? 'smooth' : 'auto' });
        }
    }, []);
    const toggle = useCallback(
        (key: string) => {
            setPart((part) => (part?.type === 'message' && part.key === key ? null : { type: 'message', key }));
            show();
        },
        [show],
    );
    const said = useRef(part);
    useEffect(() => {
        if (said.current === part) return;
        said.current = part;
        announce(inside ? `Showing ${plural(inside.only.size, 'line')}: ${label}` : 'Showing all lines');
    }, [part, inside, label]);

    const long = isLong(digest);
    const kind = long ? newError(digest) : null;
    const news = kind && newsOf(digest, kind, marks);
    return (
        <>
            {kind && news && (
                <Banner
                    tone="bad"
                    icon="alert"
                    title={news.title}
                    detail={<p className="mt-0.5 text-[12.5px] leading-snug text-fg-2">{news.text}</p>}
                    actions={
                        <Button
                            variant="primary"
                            icon="logs"
                            onClick={() => {
                                clear();
                                goToLines({ from: kind.lines[0], to: kind.lines[0] });
                            }}
                        >
                            Show the first one
                        </Button>
                    }
                />
            )}
            {long && (
                <TimeStrip
                    digest={digest}
                    marks={marks}
                    picked={part?.type === 'time' ? part : null}
                    count={inside?.only.size ?? 0}
                    onPick={(range) => setPart(range && { type: 'time', ...range })}
                    onShow={show}
                />
            )}
            {long && (
                <SameMessages digest={digest} picked={part?.type === 'message' ? part.key : null} onPick={toggle} />
            )}
            <div ref={log} className="flex min-w-0 scroll-mt-4 flex-col">
                <LogViewer {...viewer} lines={lines} onHold={hold} counts={counts} pick={pick} />
            </div>
        </>
    );
}
