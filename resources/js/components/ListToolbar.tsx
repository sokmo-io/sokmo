import { useRef, useState, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { control } from '@/components/Field';
import { ChevronsUpDown, Filter, Search } from '@/components/icons';
import { Keys } from '@/components/Kbd';
import { Tip } from '@/components/Tip';
import { useHotkey } from '@/hooks/useHotkeys';
import { useRovingFocus } from '@/hooks/useRovingFocus';
import { cn } from '@/lib/cn';
import type { Grouping } from '@/lib/groups';
import { ariaKeys } from '@/lib/hotkeys';

export interface StatusOption {
    value: string;
    label: string;
    count: number;
    /** The colour of its dot. */
    dot?: string;
}

const groupingLabels: Record<Grouping, string> = {
    project: 'Group by project',
    server: 'Group by server',
    none: 'No groups',
};

interface ListToolbarProps {
    /** What the list holds, such as "sites". */
    noun: string;
    placeholder: string;
    query: string;
    onQuery: (next: string) => void;
    status: string;
    statuses: StatusOption[];
    onStatus: (next: string) => void;
    /** On a phone the filters wait behind a button that counts the ones that are on. */
    folds: boolean;
    filters: number;
    grouping: Grouping;
    groupings: Grouping[];
    onGrouping: (next: Grouping) => void;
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
    status,
    statuses,
    onStatus,
    folds,
    filters,
    grouping,
    groupings,
    onGrouping,
    groups,
    children,
}: ListToolbarProps) {
    const search = useRef<HTMLInputElement>(null);
    const statusRow = useRovingFocus(status);
    const [filtersOpen, setFiltersOpen] = useState(false);
    const toggleLabel = groups?.open ? 'Close all groups' : 'Open all groups';

    useHotkey(
        '/',
        () => {
            search.current?.focus();
            search.current?.select();
        },
        { description: `Search the ${noun}`, group: 'This page' },
    );

    return (
        <div role="search" className="flex flex-wrap items-center gap-2 border-b border-line px-4 py-3">
            <label className={cn('relative flex min-w-0 flex-[1_1_240px]', folds && 'max-sm:basis-32')}>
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
            {folds && (
                <Button
                    variant="default"
                    icon={Filter}
                    aria-expanded={filtersOpen}
                    aria-controls="list-filters"
                    className="h-11 sm:hidden"
                    onClick={() => setFiltersOpen(!filtersOpen)}
                >
                    Filter
                    {filters > 0 && (
                        <span className="num ml-1.5 text-accent-fg">
                            {filters}
                            <span className="sr-only"> on</span>
                        </span>
                    )}
                </Button>
            )}
            <div id="list-filters" className={cn('contents', folds && !filtersOpen && 'max-sm:hidden')}>
                <div
                    {...statusRow.row}
                    role="toolbar"
                    aria-label="Filter by status"
                    className="flex max-w-full flex-wrap items-center gap-0.5 rounded-md border border-line bg-sunken p-0.5 max-lg:gap-y-3 max-sm:w-full"
                >
                    <Filter size={14} aria-hidden="true" className="mx-1.5 shrink-0 text-fg-2 max-lg:hidden" />
                    {statuses.map(({ value, label, count, dot }) => (
                        <button
                            key={value}
                            {...statusRow.item(value)}
                            type="button"
                            aria-pressed={status === value}
                            onClick={() => onStatus(value)}
                            className={cn(
                                'flex h-[26px] shrink-0 items-center gap-1.5 rounded-[5px] px-2.5 text-[12px] whitespace-nowrap transition-colors duration-100 max-lg:min-w-11! max-lg:grow max-lg:justify-center pointer-coarse:h-8',
                                status === value
                                    ? 'bg-raised font-medium text-fg shadow-[0_0_0_1px_var(--color-line-strong)]'
                                    : 'text-fg-muted hover:bg-hover hover:text-fg',
                            )}
                        >
                            {dot && <i aria-hidden="true" className={cn('size-1.5 rounded-full', dot)} />}
                            <span className="trim-text">{label}</span>
                            <span className="trim-text num text-[11px] text-fg-subtle">{count}</span>
                        </button>
                    ))}
                </div>
                {children}
                {groupings.length > 0 && (
                    <div className="flex shrink-0 items-center gap-2 max-sm:w-full">
                        <label className="flex min-w-0 max-sm:flex-1">
                            <span className="sr-only">Groups</span>
                            <select
                                value={grouping}
                                onChange={(event) => onGrouping(event.target.value as Grouping)}
                                className={cn(control, 'pr-8 text-[12px] sm:w-auto')}
                            >
                                {groupings.map((way) => (
                                    <option key={way} value={way}>
                                        {groupingLabels[way]}
                                    </option>
                                ))}
                            </select>
                        </label>
                        {groups && (
                            <Tip text={toggleLabel}>
                                <button
                                    type="button"
                                    aria-label={toggleLabel}
                                    onClick={groups.onToggle}
                                    className="tap-compact ui-press inline-flex size-8 shrink-0 items-center justify-center rounded-md border border-line-strong text-fg-2 hover:bg-hover hover:text-fg"
                                >
                                    <ChevronsUpDown size={15} aria-hidden="true" />
                                </button>
                            </Tip>
                        )}
                    </div>
                )}
            </div>
        </div>
    );
}
