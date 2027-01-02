import { useContext } from 'react';

import { useRovingFocus } from '@/hooks/useRovingFocus';
import { cn } from '@/lib/cn';

import { FilterTiles, InFilterSheet } from './FilterTiles';
import { Filter } from './icons';

/** The look of the option that is chosen, in this and in every row of filters. By day it is white on the grey track. */
export const chosen = 'bg-raised text-fg shadow-[inset_0_0_0_1px_var(--color-line-strong)] light:bg-panel';

/** E's segmented control: a sunken track, the chosen option raised with a hairline. */
export function Segmented<T extends string>({
    label,
    options,
    value,
    onChange,
    filter = true,
}: {
    label: string;
    options: Array<{ value: T; label: string }>;
    value: string;
    onChange: (value: T) => void;
    /** Off when it chooses a view and hides nothing. */
    filter?: boolean;
}) {
    const { row, item } = useRovingFocus(options.some((option) => option.value === value) ? value : options[0].value);
    if (useContext(InFilterSheet))
        return <FilterTiles label={label} options={options} value={value} onChange={onChange} />;
    return (
        <div
            {...row}
            role="toolbar"
            aria-label={label}
            className="flex max-w-full items-center gap-[3px] max-lg:gap-y-3 pointer-coarse:gap-y-3 max-sm:gap-y-4! flex-wrap rounded-inner border border-line bg-sunken p-[3px] [scrollbar-width:none] max-sm:w-full"
        >
            {filter && <Filter size={14} aria-hidden="true" className="mx-1 shrink-0 text-fg-2 max-sm:hidden" />}
            {options.map((option) => (
                <button
                    key={option.value}
                    {...item(option.value)}
                    type="button"
                    aria-pressed={value === option.value}
                    onClick={() => onChange(option.value)}
                    className={cn(
                        'tap-compact flex h-6 shrink-0 items-center rounded-knob px-2.5 text-[12px] font-medium whitespace-nowrap transition-colors duration-[120ms] focus-inset max-lg:min-w-11! pointer-coarse:h-7 pointer-coarse:min-w-11! pointer-coarse:justify-center max-sm:flex-auto max-sm:justify-center',
                        value === option.value ? chosen : 'text-fg-muted hover:text-fg',
                    )}
                >
                    <span className="trim-text">{option.label}</span>
                </button>
            ))}
        </div>
    );
}
