import { useDeferredValue, useRef, useState, type ReactNode } from 'react';
import { flushSync } from 'react-dom';

import { Button } from '@/components/Button';
import { control } from '@/components/Field';
import { Search } from '@/components/icons';
import { cn } from '@/lib/cn';
import { formatNumber, plural } from '@/lib/format';
import { searchRows } from '@/lib/siteSearch';

/** Up to this many rows are all there. A longer list shows as many, a search and a button for the rest. */
const FEW = 10;

interface ShortListProps<T> {
    rows: T[];
    /** One of the rows, such as "site". */
    noun: string;
    /** Several of them, where an "s" is not enough. */
    nouns?: string;
    label: string;
    placeholder: string;
    textOf: (row: T) => [name: string, address: string];
    /** One `<li>`. */
    children: (row: T) => ReactNode;
    /** Between the search and the rows. It goes while someone searches. */
    above?: ReactNode;
    className?: string;
}

/** The rows of a card that may be very many. The first rows are the ones that matter most. */
export function ShortList<T>({
    rows,
    noun,
    nouns,
    label,
    placeholder,
    textOf,
    children,
    above,
    className,
}: ShortListProps<T>) {
    const [query, setQuery] = useState('');
    const [whole, setWhole] = useState(false);
    const list = useRef<HTMLUListElement>(null);
    const typed = useDeferredValue(query).trim();
    const long = rows.length > FEW;
    const found = long ? searchRows(rows, typed, textOf) : rows;
    const shown = long && !typed && !whole ? found.slice(0, FEW) : found;

    function showAll() {
        flushSync(() => setWhole(true));
        // The button is gone, so the keyboard goes on at the first new row.
        list.current?.children[FEW]?.querySelector<HTMLElement>('a, summary')?.focus({ preventScroll: true });
    }

    return (
        <>
            {long && (
                <div role="search" className="px-4 pb-3 [.border-b+&]:pt-3">
                    <label className="relative flex max-w-sm max-sm:max-w-none">
                        <span className="sr-only">{placeholder}</span>
                        <Search
                            size={14}
                            aria-hidden="true"
                            className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-fg-2"
                        />
                        <input
                            type="search"
                            value={query}
                            onChange={(event) => setQuery(event.target.value)}
                            placeholder={placeholder}
                            autoComplete="off"
                            autoCapitalize="none"
                            spellCheck={false}
                            className={cn(control, 'pl-8 text-ellipsis')}
                        />
                    </label>
                    <p role="status" className="sr-only">
                        {typed && `${formatNumber(found.length)} of ${plural(rows.length, noun, nouns)}.`}
                    </p>
                </div>
            )}
            {!typed && above}
            {shown.length > 0 ? (
                <ul ref={list} aria-label={label} className={className}>
                    {shown.map(children)}
                </ul>
            ) : (
                <p className="border-t border-line px-4 py-6 text-center text-ui text-fg-muted">
                    No {noun} matches “{typed}”.
                </p>
            )}
            {shown.length < found.length && (
                <div className="border-t border-line px-[5px] py-2">
                    <Button size="sm" variant="invisible" onClick={showAll}>
                        Show all {plural(rows.length, noun, nouns)}
                    </Button>
                </div>
            )}
        </>
    );
}
