import { type ReactNode } from 'react';

import { StateShape } from '@/components/StateShape';
import { Time } from '@/components/Time';
import { useNow } from '@/hooks/useNow';
import { formatSpan, plural } from '@/lib/format';

/** The part of the line before the moment, to see that older data is there. */
const BEFORE = 16;

/**
 * A line of time. What the app saved up to `from` is in the database that the site gets; what it
 * saved after that is not. Deploys since then are marks on the line.
 */
export function MissingTime({
    from,
    fromLabel,
    until,
    deploys = [],
    what,
}: {
    from: string;
    fromLabel: ReactNode;
    /** The line ends here, or now. */
    until?: string | null;
    deploys?: string[];
    /** What is wrong with the marked part: "will be missing from the site". */
    what: string;
}) {
    const now = useNow(60_000);
    const start = Date.parse(from);
    const end = until ? Date.parse(until) : Math.max(now, start + 60_000);
    const span = formatSpan(end - start);
    const at = (moment: string) => BEFORE + ((Date.parse(moment) - start) / (end - start)) * (100 - BEFORE);
    const marks = deploys.map(at).filter((place) => place >= BEFORE && place <= 100);
    return (
        <figure className="flex flex-col gap-2">
            <p className="text-[13px] leading-relaxed text-fg">
                <b className="font-semibold text-attention-fg" suppressHydrationWarning>
                    {span} of data
                </b>{' '}
                {what}
            </p>
            <div aria-hidden="true" className="relative pt-4">
                {marks.map((place, index) => (
                    <i
                        key={index}
                        className="absolute top-0 flex h-7 -translate-x-1/2 flex-col items-center"
                        style={{ left: `clamp(5px, ${place}%, calc(100% - 5px))` }}
                    >
                        <StateShape state="deploying" />
                        <i className="block w-px flex-1 bg-cell-info" />
                    </i>
                ))}
                <div className="flex h-3 gap-0.5">
                    <i className="block rounded-l-[4px] bg-cell-ok" style={{ width: `${BEFORE}%` }} />
                    <i className="ui-missing block flex-1 rounded-r-[4px]" />
                </div>
            </div>
            <figcaption className="flex justify-between gap-3 text-[11.5px] leading-4 text-fg-muted">
                <span style={{ marginLeft: `calc(${BEFORE}% - 0.75rem)` }}>
                    {fromLabel} <Time at={from} mode="near" className="text-fg" />
                </span>
                <span className="shrink-0 text-right">{until ? <Time at={until} mode="near" /> : 'Now'}</span>
            </figcaption>
            {marks.length > 0 && (
                <p className="flex items-center gap-2 text-[12px] text-fg-muted">
                    <StateShape state="deploying" />
                    {plural(deploys.length, 'deploy')} since then
                </p>
            )}
        </figure>
    );
}
