import { Fragment, type ReactNode } from 'react';

import { ReleaseMark, type ReleaseState } from '@/components/Release';
import { StatusMark } from '@/components/StatusLed';
import { StepIcon } from '@/components/Steps';
import { useListMotion } from '@/hooks/useListMotion';
import { cn } from '@/lib/cn';

export type RailTone = 'ink' | 'step' | 'ok' | 'warn' | 'bad' | 'done' | 'pending';

export interface RailEvent {
    key: string;
    label: string;
    tone: RailTone;
    /** HH:MM:SS, the same clock the log uses. */
    time?: string | null;
    /** Happening now: drawn moving, with something ticking beside it. */
    current?: boolean;
    trailing?: ReactNode;
}

export interface RailRelease {
    sha: string;
    state: ReleaseState;
    note: string;
    tone: 'ok' | 'bad' | 'warn' | 'muted';
}

const noteTone: Record<RailRelease['tone'], string> = {
    ok: 'text-success-fg',
    bad: 'text-danger-fg',
    warn: 'text-info-fg',
    muted: 'text-fg-muted',
};

function EventMark({ tone, current }: { tone: RailTone; current: boolean }) {
    switch (tone) {
        case 'ink':
            return (
                <svg viewBox="0 0 12 12" width={10} height={10} aria-hidden="true" className="shrink-0 text-fg-muted">
                    <circle cx="6" cy="6" r="3" fill="currentColor" />
                </svg>
            );
        case 'step':
            return <StepIcon state="ok" size={12} />;
        case 'done':
            return <ReleaseMark state="rolled-back" size={13} />;
        case 'pending':
            return <StatusMark tone="neutral" size={10} />;
        case 'warn':
            return <StatusMark tone="info" size={10} pulse={current} />;
        default:
            return <StatusMark tone={tone} size={10} pulse={false} />;
    }
}

/**
 * The one "what happened" of a deploy: the releases it touched, then each
 * moment in order with its time. It wraps on narrow screens; the arrows
 * ride at the end of an item so a wrapped line never starts with one.
 */
export function DeployRail({
    releases,
    events,
    label = 'What happened',
}: {
    releases: RailRelease[];
    events: RailEvent[];
    label?: string;
}) {
    // A new label can be wider and move the moments after it too.
    const list = useListMotion<HTMLOListElement>(events.map((event) => `${event.key} ${event.label}`));
    return (
        <section
            aria-label={label}
            className="flex flex-col gap-y-1.5 rounded-lg border border-line bg-panel px-4 py-3 text-[12.5px]"
        >
            {releases.length > 0 && (
                <p className="flex flex-wrap items-center gap-x-2 gap-y-1">
                    <span className="sr-only">Releases: </span>
                    {releases.map((release, index) => (
                        <Fragment key={`${release.sha}-${index}`}>
                            {index > 0 && (
                                <span aria-hidden="true" className="text-fg-subtle">
                                    →
                                </span>
                            )}
                            <span className="inline-flex items-center gap-1.5 whitespace-nowrap">
                                <ReleaseMark state={release.state} size={14} />
                                <span className="nums font-mono text-fg">{release.sha}</span>
                                <span className={cn('font-medium', noteTone[release.tone])}>{release.note}</span>
                            </span>
                        </Fragment>
                    ))}
                </p>
            )}
            <ol ref={list} className="relative flex flex-wrap items-center gap-x-2 gap-y-1.5">
                {events.map((event, index) => (
                    <li
                        key={event.key}
                        data-item={event.key}
                        aria-current={event.current ? 'step' : undefined}
                        className={cn(
                            'inline-flex items-center gap-1.5 whitespace-nowrap',
                            event.tone === 'pending' && 'text-fg-subtle',
                        )}
                    >
                        <EventMark tone={event.tone} current={Boolean(event.current)} />
                        <span
                            className={cn(
                                'font-medium',
                                event.tone === 'bad' && 'text-danger-fg',
                                event.tone === 'warn' && 'text-info-fg',
                                event.tone === 'pending' && 'font-normal',
                            )}
                        >
                            {event.label}
                        </span>
                        {event.time && <time className="num text-[11px] text-fg-subtle">{event.time}</time>}
                        {event.trailing}
                        {index < events.length - 1 && (
                            <span aria-hidden="true" className="ml-0.5 text-line-strong">
                                →
                            </span>
                        )}
                    </li>
                ))}
            </ol>
        </section>
    );
}
