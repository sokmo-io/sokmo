import { Link } from '@inertiajs/react';
import { useLayoutEffect, useRef, useState } from 'react';

import { Card, CardHeader } from '@/components/Card';
import { Icon } from '@/components/Icon';
import { PlaceMark } from '@/components/PlaceMark';
import { Time } from '@/components/Time';
import { useInProject } from '@/hooks/useInProject';
import type { useListNav } from '@/hooks/useHotkeys';
import { formatNumber } from '@/lib/format';
import type { OverviewLine } from '@/lib/overview';

/** The first look has this many lines. */
export const LOOK_LINES = 5;

/** What needs a person, one line for each cause, the worst first. */
export function LookCard({
    lines,
    total,
    whole,
    onShowAll,
    rowProps,
}: {
    lines: OverviewLine[];
    /** With those the page did not get. */
    total: number;
    whole: boolean;
    onShowAll: () => void;
    rowProps: ReturnType<typeof useListNav>['rowProps'];
}) {
    const inProject = useInProject();
    const list = useRef<HTMLUListElement>(null);
    const [moveFocus, setMoveFocus] = useState(false);
    const shown = whole ? lines : lines.slice(0, LOOK_LINES);
    const hidden = lines.slice(shown.length);
    const hiddenTitles = hidden.map(({ title }) => title).join(' · ');

    // The button that opened the rest is gone, so the keyboard goes on with the first new line.
    useLayoutEffect(() => {
        if (moveFocus && whole) {
            list.current?.querySelectorAll<HTMLElement>('a')[LOOK_LINES]?.focus({ preventScroll: true });
            setMoveFocus(false);
        }
    }, [moveFocus, whole]);

    return (
        <Card as="section" aria-labelledby="look-title" className="@container flex flex-col">
            <CardHeader
                id="look-title"
                icon="alert"
                title="Needs a look"
                description={lines.length > 1 ? 'worst first' : undefined}
                beside
            />
            <ul ref={list} className="flex flex-1 flex-col divide-y divide-line border-t border-line">
                {shown.map((line, index) => (
                    <li
                        key={line.key}
                        {...rowProps(index)}
                        className="group kbd-row relative flex min-h-[58px] flex-auto items-center gap-3.5 px-4 py-2.5 transition-colors duration-100 hover:bg-hover"
                    >
                        <PlaceMark tone={line.tone} small>
                            <Icon name={line.kind} size={16} className="text-fg-2" />
                        </PlaceMark>
                        <div className="min-w-0 flex-1">
                            <Link
                                href={line.href}
                                className="stretch-link text-[13px] font-medium text-fg [overflow-wrap:anywhere]"
                            >
                                {line.title}
                            </Link>
                            {line.detail && (
                                <p className="text-[12px] text-pretty text-fg-muted [overflow-wrap:anywhere]">
                                    {line.detail}
                                </p>
                            )}
                        </div>
                        <Time at={line.since} mode="short" className="shrink-0 text-[12px] text-fg-muted" />
                        {/* The whole row is the link; this says what it does. */}
                        <span
                            aria-hidden="true"
                            className="grid h-7 w-[76px] shrink-0 place-items-center rounded-md border border-line-strong/70 bg-subtle text-[12px] font-medium text-fg transition-colors duration-100 group-hover:border-line-strong group-hover:bg-raised light:bg-panel @max-[30rem]:hidden"
                        >
                            <span className="trim-text">{line.several ? 'See them' : 'Open'}</span>
                        </span>
                    </li>
                ))}
            </ul>
            {hidden.length > 0 ? (
                <div className="mt-auto flex min-h-11 items-center justify-between gap-4 border-t border-line px-4 py-2 text-[12px]">
                    <span title={hiddenTitles} className="min-w-0 text-pretty text-fg-muted sm:truncate">
                        {hiddenTitles}
                    </span>
                    <button
                        type="button"
                        onClick={() => {
                            setMoveFocus(true);
                            onShowAll();
                        }}
                        className="tap-compact shrink-0 text-accent-fg hover:underline"
                    >
                        Show {formatNumber(hidden.length)} more
                    </button>
                </div>
            ) : (
                total > lines.length && (
                    <div className="mt-auto flex min-h-11 items-center border-t border-line px-4 py-2 text-[12px]">
                        <Link
                            href={inProject('/sites?status=problem')}
                            className="tap-compact text-accent-fg hover:underline"
                        >
                            Show all sites with a problem
                        </Link>
                    </div>
                )
            )}
        </Card>
    );
}
