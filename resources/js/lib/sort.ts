import { compareText } from './format';

export type SortValue = string | number | null | undefined;

/** `name` is ascending, `-name` is descending, `none` is the page's own order. */
export type Sorting = string;

export const UNSORTED: Sorting = 'none';

export function sortedBy(sorting: Sorting, key: string): 'ascending' | 'descending' | undefined {
    return sorting === key ? 'ascending' : sorting === `-${key}` ? 'descending' : undefined;
}

/** Ascending, descending, then back to the page's own order. */
export function nextSorting(sorting: Sorting, key: string): Sorting {
    const now = sortedBy(sorting, key);
    return now === 'ascending' ? `-${key}` : now ? UNSORTED : key;
}

const empty = (value: SortValue) =>
    value === null || value === undefined || value === '' || (typeof value === 'number' && Number.isNaN(value));

/** A time as a number, so times written in different ways still compare. */
export function timeValue(at: string | null | undefined): number | null {
    return at ? Date.parse(at) : null;
}

/** Rows without a value go last both ways. Rows with the same value keep the order they came in. */
export function sortRows<T>(
    rows: T[],
    columns: Array<{ key: string; value?: (row: T) => SortValue }>,
    sorting: Sorting,
): T[] {
    const column = columns.find(({ key }) => sortedBy(sorting, key));
    if (!column?.value) return rows;
    const { key, value } = column;
    const way = sortedBy(sorting, key) === 'ascending' ? 1 : -1;
    return rows
        .map((row) => ({ row, value: value(row) }))
        .sort((a, b) => {
            if (empty(a.value) || empty(b.value)) return Number(empty(a.value)) - Number(empty(b.value));
            return typeof a.value === 'number' && typeof b.value === 'number'
                ? way * (a.value - b.value)
                : way * compareText(String(a.value), String(b.value));
        })
        .map(({ row }) => row);
}
