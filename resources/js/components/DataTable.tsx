import {
    useLayoutEffect,
    useRef,
    useState,
    type ComponentPropsWithRef,
    type CSSProperties,
    type KeyboardEvent,
    type PointerEvent,
    type ReactNode,
} from 'react';

import { usePersistentChoice } from '@/hooks/usePersistentChoice';
import { useStuck } from '@/hooks/useStuck';
import { announce } from '@/lib/announce';
import { cn } from '@/lib/cn';
import { nextSorting, sortedBy, UNSORTED, type Sorting, type SortValue } from '@/lib/sort';

import { ArrowDown, ArrowUp, Sort } from './icons';
import { Tip } from './Tip';

/*
 * The panel's tables. They are real table elements, laid out as a grid per
 * row: the widths come from the column list and never from the content, a row
 * can hold a link over its full width (Safari ignores `position: relative` on
 * a normal table row), and in a narrow card the same cells stack. A changed
 * `display` can hide a table from screen readers, so every part says its role.
 */

export interface Column<T> {
    key: string;
    label: string;
    /** A grid track. One column takes the rest with `minmax(…, 1fr)`. */
    width: string;
    align?: 'right' | 'center';
    /** What the column sorts by. Leave it out when the server sends the rows in pages. */
    value?: (row: T) => SortValue;
    /** What its two orders are called in a list of orders. Without it "A to Z" and "Z to A". */
    ways?: [up: string, down: string];
    /** The label is only read out, as over a column of buttons. */
    quiet?: boolean;
    /** Where the browser remembers the width a person gave it. Only for columns right of the one that takes the rest. */
    resize?: string;
    /** The column is left out in a narrower card. Its cells need `cellFrom` with the same width. One width for a table. */
    from?: From;
    className?: string;
}

type From = '58rem' | '62rem';

export const cellFrom: Record<From, string> = {
    '58rem': '@max-[58rem]:hidden',
    '62rem': '@max-[62rem]:hidden',
};

/** The track goes with the column, or every column after it would take the width of the one before. */
const tracksFrom: Record<From, string> = {
    '58rem': '[--columns:var(--columns-all)] @max-[58rem]:[--columns:var(--columns-fewer)]',
    '62rem': '[--columns:var(--columns-all)] @max-[62rem]:[--columns:var(--columns-fewer)]',
};

/** From which width of the card the rows are columns. Below it they stack, as each row lays itself out. */
type Stack = '36rem' | '44rem' | '50rem';

/** Put the same width on the table's `stack` and on each row. */
export const columnsFrom: Record<Stack, string> = {
    '36rem': '@min-[36rem]:grid @min-[36rem]:[grid-template-columns:var(--columns)]',
    '44rem': '@min-[44rem]:grid @min-[44rem]:[grid-template-columns:var(--columns)]',
    '50rem': '@min-[50rem]:grid @min-[50rem]:[grid-template-columns:var(--columns)]',
};

/**
 * Stacked, the heads are a line of sort buttons, with an arrow each to say so.
 * Without any that sort they are only read out.
 */
const stacked: Record<Stack, { bar: string; none: string; cell: string; right: string; arrow: string }> = {
    '36rem': {
        bar: '@max-[36rem]:flex @max-[36rem]:flex-wrap',
        none: '@max-[36rem]:sr-only [@media(height>=30rem)]:@min-[36rem]:sticky',
        cell: '@max-[36rem]:sr-only',
        // The arrow goes before the label, so the label lines up with its numbers.
        right: '@min-[36rem]:justify-end @min-[36rem]:*:flex-row-reverse',
        arrow: '@min-[36rem]:not-pointer-coarse:opacity-0',
    },
    '44rem': {
        bar: '@max-[44rem]:flex @max-[44rem]:flex-wrap',
        none: '@max-[44rem]:sr-only [@media(height>=30rem)]:@min-[44rem]:sticky',
        cell: '@max-[44rem]:sr-only',
        // The arrow goes before the label, so the label lines up with its numbers.
        right: '@min-[44rem]:justify-end @min-[44rem]:*:flex-row-reverse',
        arrow: '@min-[44rem]:not-pointer-coarse:opacity-0',
    },
    '50rem': {
        bar: '@max-[50rem]:flex @max-[50rem]:flex-wrap',
        none: '@max-[50rem]:sr-only [@media(height>=30rem)]:@min-[50rem]:sticky',
        cell: '@max-[50rem]:sr-only',
        // The arrow goes before the label, so the label lines up with its numbers.
        right: '@min-[50rem]:justify-end @min-[50rem]:*:flex-row-reverse',
        arrow: '@min-[50rem]:not-pointer-coarse:opacity-0',
    },
};

interface DataTableProps<T> {
    label?: string;
    labelledBy?: string;
    columns: Array<Column<T>>;
    stack?: Stack;
    sorting?: Sorting;
    onSort?: (next: Sorting) => void;
    /** The page's own order in a few words, such as "problems first". */
    order?: string;
    /**
     * The column names stay in place, scroll away with the rows because something above them stays, or are
     * only read out, because the table above this one shows them.
     */
    head?: 'stays' | 'scrolls' | 'read';
    className?: string;
    children: ReactNode;
}

export function DataTable<T>({
    label,
    labelledBy,
    columns,
    stack,
    sorting = UNSORTED,
    onSort,
    order = 'the usual order',
    head: headLook = 'stays',
    className,
    children,
}: DataTableProps<T>) {
    const { mark, head, stuck } = useStuck<HTMLTableSectionElement>();
    const sortable = Boolean(onSort) && headLook !== 'read' && columns.some((column) => column.value);
    const tracks = (shown: Array<Column<T>>) =>
        shown
            .map(({ key, width, resize }) => (resize ? `minmax(${MIN}px, var(--width-${key}, ${width}))` : width))
            .join(' ');
    const from = columns.find((column) => column.from)?.from;
    const widths = from
        ? { '--columns-all': tracks(columns), '--columns-fewer': tracks(columns.filter((column) => !column.from)) }
        : { '--columns': tracks(columns) };

    function sort(column: Column<T>) {
        const next = nextSorting(sorting, column.key);
        const way = sortedBy(next, column.key);
        onSort?.(next);
        announce(way ? `Sorted by ${column.label.toLowerCase()}, ${way}.` : `Sorted by ${order}.`);
    }

    return (
        <div className={cn('@container min-w-0', className)}>
            <div ref={mark} aria-hidden="true" />
            <table
                role="table"
                aria-label={label}
                aria-labelledby={labelledBy}
                className={cn('block', from && tracksFrom[from])}
                style={widths as CSSProperties}
            >
                <thead
                    ref={head}
                    role="rowgroup"
                    className={cn(
                        'block border-b border-line bg-panel',
                        headLook === 'read' && 'sr-only',
                        headLook === 'stays' &&
                            cn(
                                'table-head top-[var(--stuck-top)] z-10 transition-shadow duration-150',
                                stuck && 'shadow-stuck',
                                // Not on a phone: the sort buttons take two lines, too much to keep on the screen.
                                stack && !sortable
                                    ? stacked[stack].none
                                    : '[@media(height>=30rem)]:@min-[30rem]:sticky',
                            ),
                    )}
                >
                    <tr
                        role="row"
                        className={cn(
                            'lbl items-center gap-x-3 px-4 tracking-[0.06em]',
                            stack
                                ? cn(columnsFrom[stack], stacked[stack].bar)
                                : 'grid [grid-template-columns:var(--columns)]',
                        )}
                    >
                        {columns.map((column) => {
                            const way = sortedBy(sorting, column.key);
                            const sorts = sortable && column.value;
                            return (
                                <th
                                    key={column.key}
                                    role="columnheader"
                                    scope="col"
                                    aria-sort={sorts ? way : undefined}
                                    // Or the handle's width would be read as part of the name.
                                    aria-label={column.resize && column.label}
                                    className={cn(
                                        'relative flex min-h-8 min-w-0 items-center text-left font-medium',
                                        column.align === 'right' && (stack ? stacked[stack].right : 'justify-end'),
                                        column.align === 'center' && 'justify-center',
                                        stack && !sorts && stacked[stack].cell,
                                        column.from && cellFrom[column.from],
                                        column.className,
                                    )}
                                >
                                    {sorts ? (
                                        <SortButton
                                            label={column.label}
                                            way={way}
                                            order={order}
                                            hint={stack && stacked[stack].arrow}
                                            onSort={() => sort(column)}
                                        />
                                    ) : (
                                        <span className={cn(column.quiet && 'sr-only')}>{column.label}</span>
                                    )}
                                    {column.resize && (
                                        <WidthHandle
                                            column={column}
                                            storageKey={column.resize}
                                            inert={headLook === 'read'}
                                        />
                                    )}
                                </th>
                            );
                        })}
                    </tr>
                </thead>
                <tbody role="rowgroup" className="block divide-y divide-line-muted">
                    {children}
                </tbody>
            </table>
        </div>
    );
}

export function Row({ className, ...props }: ComponentPropsWithRef<'tr'>) {
    return <tr {...props} role="row" className={cn('relative gap-x-3 px-4', className)} />;
}

/** `head` marks the cell that names the row. */
export function Cell({ head, className, ...props }: ComponentPropsWithRef<'td'> & { head?: boolean }) {
    const Tag = head ? 'th' : 'td';
    return (
        <Tag
            {...props}
            role={head ? 'rowheader' : 'cell'}
            scope={head ? 'row' : undefined}
            className={cn('block min-w-0', head && 'text-left font-normal', className)}
        />
    );
}

interface SortButtonProps {
    label: string;
    way: 'ascending' | 'descending' | undefined;
    order: string;
    /** Hides the arrow of a column that sorts until a mouse or the keyboard is on it. */
    hint?: string;
    onSort: () => void;
}

function SortButton({ label, way, order, hint, onSort }: SortButtonProps) {
    const Arrow = way === 'ascending' ? ArrowUp : way ? ArrowDown : Sort;
    return (
        <Tip text={way === 'ascending' ? 'Sort descending' : way ? `Go back to ${order}` : 'Sort ascending'}>
            <button
                type="button"
                onClick={onSort}
                className={cn(
                    'group/sort inline-flex min-h-8 min-w-0 items-center gap-1 rounded-sm tracking-[inherit] whitespace-nowrap uppercase focus-inset hover:text-fg',
                    way && 'text-fg',
                )}
            >
                {label}
                <Arrow
                    size={14}
                    aria-hidden="true"
                    className={cn(
                        'shrink-0 group-hover/sort:opacity-100 group-focus-visible/sort:opacity-100',
                        way ? 'text-accent-fg' : hint,
                    )}
                />
            </button>
        </Tip>
    );
}

// ------------------------------------------------------------- column widths

const MIN = 64;
const MAX = 640;
const STEP = 4;
const AUTO = 'auto';
const widths = [AUTO, ...Array.from({ length: (MAX - MIN) / STEP + 1 }, (_, i) => String(MIN + i * STEP))];
const allowed = (width: number) => String(Math.min(MAX, Math.max(MIN, Math.ceil(width / STEP) * STEP)));

/** On the column's left edge: the column left of it takes the rest, so that is the edge that moves. */
function WidthHandle<T>({ column, storageKey, inert }: { column: Column<T>; storageKey: string; inert: boolean }) {
    const [saved, save] = usePersistentChoice(storageKey, widths, AUTO);
    const [now, setNow] = useState(MIN);
    const drag = useRef<{ x: number; width: number; next: number } | null>(null);
    const handle = useRef<HTMLDivElement>(null);
    const variable = `--width-${column.key}`;
    const measured = () => handle.current?.parentElement?.offsetWidth ?? MIN;
    // From the handle: the table's own ref is not set yet when the saved width goes on.
    const table = () => handle.current?.closest('table');

    useLayoutEffect(() => {
        const style = handle.current?.closest('table')?.style;
        if (saved === AUTO) style?.removeProperty(variable);
        else style?.setProperty(variable, `${saved}px`);
        setNow(Math.round(handle.current?.parentElement?.offsetWidth ?? MIN));
    }, [saved, variable]);

    /** The width at which nothing in the column is cut off: at the smallest width, all that needs more overflows. */
    function widest(): number {
        const element = table();
        const at = handle.current?.closest('th')?.cellIndex;
        if (!element || at === undefined) return MIN;
        const before = element.style.getPropertyValue(variable);
        element.style.setProperty(variable, `${MIN}px`);
        let most = MIN;
        for (const row of element.rows) {
            const cell = row.cells[at];
            for (const part of [cell, ...cell.querySelectorAll<HTMLElement>('*')]) {
                // Text for screen readers only is one pixel wide.
                if (part.clientWidth > 1 && part.scrollWidth > part.clientWidth)
                    most = Math.max(most, part.scrollWidth + cell.offsetWidth - part.offsetWidth);
            }
        }
        element.style.setProperty(variable, before);
        return most;
    }

    function onPointerDown(event: PointerEvent<HTMLDivElement>) {
        if (event.button !== 0 || drag.current) return;
        event.currentTarget.setPointerCapture(event.pointerId);
        const width = measured();
        drag.current = { x: event.clientX, width, next: width };
    }

    function onPointerMove(event: PointerEvent<HTMLDivElement>) {
        const start = drag.current;
        if (!start || event.clientX === start.x) return;
        start.next = Math.min(MAX, Math.max(MIN, start.width + start.x - event.clientX));
        table()?.style.setProperty(variable, `${start.next}px`);
    }

    function onPointerUp() {
        const end = drag.current;
        drag.current = null;
        if (!end || end.next === end.width) return;
        const next = allowed(end.next);
        // Back at the saved width nothing renders again, so the dragged width would stay.
        table()?.style.setProperty(variable, `${next}px`);
        save(next);
    }

    function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
        const next = {
            ArrowLeft: measured() + STEP * 4,
            ArrowRight: measured() - STEP * 4,
            Home: MIN,
            End: MAX,
            Enter: event.key === 'Enter' ? widest() : 0,
        }[event.key];
        if (next === undefined || event.metaKey || event.ctrlKey || event.altKey) return;
        event.preventDefault();
        event.stopPropagation();
        save(allowed(next));
    }

    return (
        <div
            ref={handle}
            inert={inert}
            title="Drag, or use the arrow keys. Double-click or Enter fits the longest value."
            role="separator"
            aria-orientation="vertical"
            aria-label={`Width of ${column.label}`}
            aria-valuemin={MIN}
            aria-valuemax={MAX}
            aria-valuenow={Math.min(MAX, Math.max(MIN, now))}
            aria-valuetext={`${now} pixels`}
            tabIndex={0}
            onFocus={() => setNow(Math.round(measured()))}
            onPointerDown={onPointerDown}
            onPointerMove={onPointerMove}
            onPointerUp={onPointerUp}
            onPointerCancel={onPointerUp}
            onDoubleClick={() => save(allowed(widest()))}
            onKeyDown={onKeyDown}
            className="absolute inset-y-0 -left-2.5 w-2 cursor-col-resize touch-none after:absolute after:inset-y-2 after:left-1/2 after:w-px after:bg-line hover:after:bg-line-strong focus-visible:after:bg-accent active:after:bg-accent @max-[50rem]:hidden pointer-coarse:hidden"
        />
    );
}
