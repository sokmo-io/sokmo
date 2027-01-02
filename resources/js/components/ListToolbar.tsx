import { useRef, type ReactNode } from 'react';

import { control } from '@/components/Field';
import { filterRow, FilterTiles, StateDot } from '@/components/FilterTiles';
import { ChevronsUpDown, Filter, Search, X } from '@/components/icons';
import { Keys } from '@/components/Kbd';
import { FilterSheet } from '@/components/Phone';
import { Tip } from '@/components/Tip';
import { useHotkey } from '@/hooks/useHotkeys';
import { useRovingFocus } from '@/hooks/useRovingFocus';
import { useWide } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { chosen } from '@/components/Segmented';
import type { Grouping } from '@/lib/groups';
import { ariaKeys } from '@/lib/hotkeys';
import { Picker } from '@/components/Picker';

export interface StatusOption {
    value: string;
    label: string;
    count: number;
    /** A long label needs both columns in the filter sheet. */
    full?: boolean;
    /** The colour of its dot. */
    dot?: string;
}

const groupingLabels: Record<Grouping, string> = {
    project: 'Group by project',
    server: 'Group by server',
    none: 'No groups',
};
/** The same beside the word "Groups". */
const groupingWords: Record<Grouping, string> = { project: 'By project', server: 'By server', none: 'None' };

/** A filter that is on, as the list says it on a phone. */
export interface ActiveFilter {
    label: string;
    mark?: ReactNode;
    off: () => void;
}

interface ListToolbarProps {
    /** What the list holds, such as "sites". */
    noun: string;
    placeholder: string;
    query: string;
    onQuery: (next: string) => void;
    status?: string;
    /** Without any there is only the search. */
    statuses?: StatusOption[];
    onStatus?: (next: string) => void;
    /** On a phone and a tablet the filters are in a sheet. The ones that are on stand below the search. */
    active?: ActiveFilter[];
    /** How many rows are left, such as "14 sites". */
    left?: string;
    grouping?: Grouping;
    groupings?: Grouping[];
    onGrouping?: (next: Grouping) => void;
    /** Set while there are groups: whether one is open, and the button that closes or opens them all. */
    groups?: { open: boolean; onToggle: () => void };
    /** More filters, after the states. */
    children?: ReactNode;
}

/** The search, the states and the groups of a long list, in one row above it. */
export function ListToolbar({
    noun,
    placeholder,
    query,
    onQuery,
    status = '',
    statuses = [],
    onStatus,
    active = [],
    left,
    grouping = 'none',
    groupings = [],
    onGrouping,
    groups,
    children,
}: ListToolbarProps) {
    const search = useRef<HTMLInputElement>(null);
    const statusRow = useRovingFocus(status);
    const wide = useWide();
    const toggleLabel = groups?.open ? 'Close all groups' : 'Open all groups';

    useHotkey(
        '/',
        () => {
            search.current?.focus();
            search.current?.select();
        },
        { description: `Search the ${noun}`, group: 'This page' },
    );

    const states = wide ? (
        <div
            {...statusRow.row}
            role="toolbar"
            aria-label="Filter by status"
            className="flex max-w-full flex-wrap items-center gap-0.5 rounded-md border border-line bg-sunken p-0.5"
        >
            <Filter size={14} aria-hidden="true" className="mx-1.5 shrink-0 text-fg-2" />
            {statuses.map(({ value, label, count, dot }) => (
                <button
                    key={value}
                    {...statusRow.item(value)}
                    type="button"
                    aria-pressed={status === value}
                    onClick={() => onStatus?.(value)}
                    className={cn(
                        'flex h-[26px] shrink-0 items-center gap-1.5 rounded-knob px-2.5 text-[12px] whitespace-nowrap transition-colors duration-100 pointer-coarse:h-[30px]',
                        status === value ? cn('font-medium', chosen) : 'text-fg-muted hover:bg-hover hover:text-fg',
                    )}
                >
                    {dot && <StateDot className={dot} />}
                    <span className="trim-text">{label}</span>
                    <span className="trim-text nums text-[11.5px] text-fg-subtle">{count}</span>
                </button>
            ))}
        </div>
    ) : (
        <FilterTiles
            label="Status"
            value={status}
            options={statuses.map(({ dot, ...option }) => ({
                ...option,
                mark: dot && <StateDot className={dot} />,
            }))}
            onChange={(next) => onStatus?.(next)}
        />
    );

    const groupMenu = groupings.length > 0 && (
        <Picker
            label="Groups"
            size="bar"
            value={grouping}
            options={groupings.map((way) => ({ value: way, label: (wide ? groupingLabels : groupingWords)[way] }))}
            onChange={(way) => onGrouping?.(way as Grouping)}
        />
    );

    return (
        <div role="search" className="flex flex-wrap items-center gap-2 border-b border-line px-4 py-3">
            <label className="bar-field relative flex min-w-0 flex-[1_1_210px] max-lg:basis-32">
                <span className="sr-only">Search {noun}</span>
                <Search
                    size={14}
                    aria-hidden="true"
                    className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-fg-2"
                />
                <input
                    ref={search}
                    type="search"
                    value={query}
                    onChange={(event) => onQuery(event.target.value)}
                    onKeyDown={(event) => {
                        if (event.key === 'Escape' && query === '') {
                            event.currentTarget.blur();
                        }
                    }}
                    placeholder={placeholder}
                    aria-keyshortcuts={ariaKeys('/')}
                    autoComplete="off"
                    autoCapitalize="none"
                    spellCheck={false}
                    className={cn(control, 'pr-8 pl-8 text-ellipsis max-sm:pr-2.5')}
                />
                <Keys
                    keys="/"
                    className="pointer-events-none absolute top-1/2 right-2 -translate-y-1/2 pointer-coarse:hidden max-sm:hidden"
                />
            </label>
            {statuses.length > 0 && (
                <FilterSheet
                    tablet
                    title={`Filter the ${noun}`}
                    on={active.length}
                    done={left && `Show ${left}`}
                    onClear={() => active.forEach(({ off }) => off())}
                >
                    {states}
                    {wide ? (
                        // Without room for all of them, they go to the next line together.
                        <div className="flex flex-wrap items-center gap-2 empty:hidden">
                            {children}
                            {groupMenu && (
                                <div className="flex shrink-0 items-center gap-2">
                                    {groupMenu}
                                    {groups && (
                                        <Tip text={toggleLabel}>
                                            <button
                                                type="button"
                                                aria-label={toggleLabel}
                                                onClick={groups.onToggle}
                                                className="tap-compact ui-press inline-flex size-8 shrink-0 items-center justify-center rounded-md border border-line-strong text-fg-2 hover:bg-hover hover:text-fg pointer-coarse:size-9"
                                            >
                                                <ChevronsUpDown size={16} aria-hidden="true" />
                                            </button>
                                        </Tip>
                                    )}
                                </div>
                            )}
                        </div>
                    ) : (
                        <>
                            {children}
                            {groupMenu}
                            {groups && (
                                <button type="button" onClick={groups.onToggle} className={filterRow}>
                                    <span className="mr-auto">{toggleLabel}</span>
                                    <ChevronsUpDown size={16} aria-hidden="true" className="shrink-0 text-fg-2" />
                                </button>
                            )}
                        </>
                    )}
                </FilterSheet>
            )}
            {!wide && active.length > 0 && (
                <ul aria-label="Filters that are on" className="flex w-full flex-wrap gap-2">
                    {active.map(({ label, mark, off }) => (
                        <li key={label} className="flex max-w-full min-w-0">
                            <button
                                type="button"
                                aria-label={`Take off the filter ${label}`}
                                onClick={off}
                                className="tap-compact ui-press inline-flex h-8 max-w-full min-w-0 items-center gap-2 rounded-full border border-accent-line bg-accent-muted pr-2.5 pl-3 text-[12.5px] text-fg"
                            >
                                {mark}
                                <span className="-my-1 min-w-0 truncate py-1">{label}</span>
                                <X size={12} aria-hidden="true" className="shrink-0 text-fg-2" />
                            </button>
                        </li>
                    ))}
                </ul>
            )}
        </div>
    );
}
