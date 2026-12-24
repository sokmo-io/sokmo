import { useId, type ReactNode } from 'react';

import { ChoiceBadge, type ChoiceMark } from '@/components/ChoiceBadge';
import { ValidationMessage } from '@/components/Field';
import { useNow } from '@/hooks/useNow';
import { cn } from '@/lib/cn';
import { formatMonth } from '@/lib/format';

export interface VersionOption {
    value: string;
    label: string;
    /** The day of its last fixes of any kind, such as "2030-11-14". */
    until: string;
    /** After this day it gets security fixes only. */
    allUntil?: string;
    badge?: ChoiceMark;
    /** Why it cannot be chosen, in place of its dates. */
    refused?: string;
}

const DAY = 24 * 60 * 60_000;

/** The years between two moments, each with its place in percent. The first weeks belong to "Today". */
function years(now: number, end: number) {
    const marks = [];
    for (let year = new Date(now).getUTCFullYear() + 1; Date.UTC(year, 0) < end; year++) {
        const at = ((Date.UTC(year, 0) - now) / (end - now)) * 100;
        if (at > 12 && at < 97) marks.push({ year, at });
    }
    // Many years stand too close to read each: every second one is enough then.
    if (marks.length <= 5) return marks;
    return marks.filter(({ at }) => at > 20).filter((_, index) => index % 2 === 0);
}

const row =
    'grid grid-cols-[1rem_3.25rem_minmax(0,1fr)_auto] gap-x-2.5 px-2 @md:grid-cols-[1rem_3.25rem_minmax(0,1fr)_4rem_4.75rem]';

/** Versions of one program under each other, with a bar for how long each still gets fixes. */
export function VersionList({
    legend,
    name,
    value,
    options,
    onChange,
    error,
    autoFocus = false,
    plain = false,
}: {
    legend: ReactNode;
    name: string;
    value: string | null;
    options: VersionOption[];
    onChange: (value: string) => void;
    error?: string;
    autoFocus?: boolean;
    /** Without its legend and frame, or only without the legend, where both are there already. */
    plain?: boolean | 'framed';
}) {
    const id = useId();
    const now = useNow(60 * 60_000);
    const end = Math.max(now + DAY, ...options.map((option) => Date.parse(option.until)));
    const place = (day: string) => Math.min(100, Math.max(0, ((Date.parse(day) - now) / (end - now)) * 100));
    const marks = years(now, end);
    const twoKinds = options.some((option) => option.allUntil);

    return (
        <fieldset
            role="radiogroup"
            className="@container min-w-0"
            aria-invalid={error ? true : undefined}
            aria-describedby={error ? `${id}-error` : undefined}
        >
            <legend className={plain ? 'sr-only' : 'mb-1.5 text-[12.5px] font-medium text-fg'}>{legend}</legend>
            <div className={cn('grid gap-0.5', plain !== true && 'rounded-lg border border-line p-1')}>
                <div
                    aria-hidden="true"
                    className={cn(row, 'hidden h-6 items-center text-[11px] leading-4 text-fg-muted @md:grid')}
                >
                    <span className="relative col-start-3 h-4">
                        <span className="absolute left-0">Today</span>
                        {marks.map(({ year, at }) => (
                            <span
                                key={year}
                                className="absolute -translate-x-1/2 tabular-nums"
                                style={{ left: `${at}%` }}
                            >
                                {year}
                            </span>
                        ))}
                    </span>
                    <span className="text-right">Fixes until</span>
                </div>
                {options.map(({ value: version, label, until, allUntil, badge, refused }, index) => {
                    const all = place(allUntil ?? until);
                    return (
                        <label
                            key={version}
                            className={cn(
                                row,
                                'group/version cursor-pointer items-center gap-y-1.5 rounded-md py-2.5 transition-colors duration-[120ms] hover:bg-hover has-checked:bg-accent-muted has-disabled:cursor-not-allowed has-disabled:hover:bg-transparent @md:h-9 @md:py-0 pointer-coarse:@md:h-11',
                                'has-focus-visible:outline-2 has-focus-visible:-outline-offset-2 has-focus-visible:outline-(--color-ring)',
                            )}
                        >
                            <input
                                type="radio"
                                name={name}
                                value={version}
                                checked={value === version}
                                disabled={Boolean(refused)}
                                data-autofocus={(autoFocus && value === version) || undefined}
                                onChange={() => onChange(version)}
                                className="size-4 shrink-0 accent-accent-fg focus-visible:outline-none"
                            />
                            <span
                                className={cn(
                                    'text-[12.5px] font-medium whitespace-nowrap tabular-nums',
                                    refused ? 'text-fg-muted' : 'text-fg',
                                )}
                            >
                                {label}
                            </span>
                            {refused ? (
                                <span className="col-span-2 col-start-2 text-[12px] leading-snug [overflow-wrap:anywhere] text-fg-muted @md:col-span-3 @md:col-start-3">
                                    {refused}
                                </span>
                            ) : (
                                <>
                                    <span className="sr-only">
                                        {allUntil &&
                                            Date.parse(allUntil) > now &&
                                            `All fixes until ${formatMonth(allUntil)}. `}
                                        {allUntil ? 'Security fixes' : 'Fixes'} until {formatMonth(until)}.
                                    </span>
                                    <span
                                        aria-hidden="true"
                                        className="relative col-span-2 col-start-2 row-start-2 h-2 rounded-full bg-line-muted @md:col-span-1 @md:col-start-3 @md:row-start-1"
                                    >
                                        <span
                                            style={{ width: `${place(until)}%`, animationDelay: `${index * 30}ms` }}
                                            className="absolute inset-y-0 left-0 flex origin-left animate-[reveal-x_240ms_var(--ease-out)_backwards] overflow-hidden rounded-full bg-fg-subtle/55 group-has-checked/version:bg-accent-fg/50"
                                        >
                                            <span
                                                style={{ width: `${(all / Math.max(place(until), 0.01)) * 100}%` }}
                                                className="bg-fg-subtle group-has-checked/version:bg-accent-fg"
                                            />
                                        </span>
                                    </span>
                                    <span
                                        aria-hidden="true"
                                        className="col-start-4 row-start-2 text-right text-[12px] whitespace-nowrap text-fg-muted tabular-nums group-has-checked/version:text-fg @md:row-start-1"
                                    >
                                        <span className="@md:hidden">until </span>
                                        {formatMonth(until)}
                                    </span>
                                    {badge && (
                                        <ChoiceBadge
                                            mark={badge}
                                            className="col-span-2 col-start-3 row-start-1 justify-self-end @md:col-span-1 @md:col-start-5"
                                        />
                                    )}
                                </>
                            )}
                        </label>
                    );
                })}
            </div>
            {twoKinds && (
                <p className="mt-2 flex flex-wrap gap-x-4 gap-y-1 text-[11.5px] leading-4 text-fg-muted">
                    <span className="flex items-center gap-1.5">
                        <span aria-hidden="true" className="h-2 w-4 rounded-full bg-fg-subtle" />
                        All fixes
                    </span>
                    <span className="flex items-center gap-1.5">
                        <span aria-hidden="true" className="h-2 w-4 rounded-full bg-fg-subtle/55" />
                        Security fixes only
                    </span>
                </p>
            )}
            {error && <ValidationMessage id={`${id}-error`}>{error}</ValidationMessage>}
        </fieldset>
    );
}
