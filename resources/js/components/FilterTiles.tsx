import { createContext, useId, type ReactNode } from 'react';

import { useRovingFocus } from '@/hooks/useRovingFocus';
import { cn } from '@/lib/cn';
import { formatNumber } from '@/lib/format';

/** On inside the sheet that holds the filters of a list. A menu is a row there, and a set of choices is tiles. */
export const InFilterSheet = createContext(false);

/** A dot in the colour of a state. */
export const StateDot = ({ className }: { className: string }) => (
    <i aria-hidden="true" className={cn('size-1.5 shrink-0 rounded-full', className)} />
);

interface Tile<T extends string> {
    value: T;
    label: string;
    count?: number;
    full?: boolean;
    /** Before the label, such as the dot of a state. */
    mark?: ReactNode;
}

/** A few choices as equal tiles in two columns. With an odd number the first one, "All", takes a whole line. */
export function FilterTiles<T extends string>({
    label,
    options,
    value,
    onChange,
}: {
    label: string;
    options: Array<Tile<T>>;
    value: string;
    onChange: (value: T) => void;
}) {
    const heading = useId();
    const singles = options.filter((option) => !option.full).length;
    const { row, item } = useRovingFocus(options.some((option) => option.value === value) ? value : options[0].value);
    return (
        <div className="flex flex-col gap-2 border-t border-line-muted px-4 py-4 first:border-t-0 first:pt-0 sm:px-5">
            <span id={heading} className="text-[13px] text-fg-muted">
                {label}
            </span>
            <div
                {...row}
                role="toolbar"
                aria-labelledby={heading}
                className={cn('grid grid-cols-2 gap-2', singles % 2 === 1 && '[&>:first-child]:col-span-2')}
            >
                {options.map((option) => (
                    <button
                        key={option.value}
                        {...item(option.value)}
                        type="button"
                        aria-pressed={value === option.value}
                        onClick={() => onChange(option.value)}
                        className={cn(
                            'ui-press flex h-11 min-w-0 items-center gap-2 rounded-md border px-3 text-left text-[13px] text-fg transition-colors duration-100',
                            option.full && 'col-span-2',
                            value === option.value
                                ? 'border-accent-line bg-accent-muted font-medium'
                                : 'border-line-strong/70 bg-subtle light:bg-panel',
                        )}
                    >
                        {option.mark}
                        <span className="min-w-0 flex-1 truncate">{option.label}</span>
                        {option.count !== undefined && (
                            <span className="nums shrink-0 text-[12px] text-fg-muted">
                                {formatNumber(option.count)}
                            </span>
                        )}
                    </button>
                ))}
            </div>
        </div>
    );
}

/** A line of the sheet: what it sets at the start, and what is chosen at the end. */
export const filterRow =
    'focus-inset flex min-h-12 w-full items-center gap-3 border-t border-line-muted px-4 text-left text-[13px]! text-fg first:border-t-0 active:bg-hover disabled:opacity-60 sm:px-5';
