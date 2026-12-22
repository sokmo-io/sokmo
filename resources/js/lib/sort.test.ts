import { describe, expect, it } from 'vite-plus/test';

import { nextSorting, sortRows, timeValue, UNSORTED, type SortValue } from './sort';

const columns = [{ key: 'value', value: (row: { value: SortValue }) => row.value }, { key: 'fixed' }];
const order = (values: SortValue[], sorting: string) =>
    sortRows(
        values.map((value) => ({ value })),
        columns,
        sorting,
    ).map(({ value }) => value);

describe('sortRows', () => {
    it('reads numbers inside names and ignores case', () => {
        expect(order(['site 10', 'Site 9', 'app', 'site 2'], 'value')).toEqual(['app', 'site 2', 'Site 9', 'site 10']);
    });

    it('keeps empty values last both ways, but not zero', () => {
        const values = [null, 3, undefined, 0, Number.NaN, 12];
        expect(order(values, 'value')).toEqual([0, 3, 12, null, undefined, Number.NaN]);
        expect(order(values, '-value')).toEqual([12, 3, 0, null, undefined, Number.NaN]);
        expect(order(['', 'b', 'a'], '-value')).toEqual(['b', 'a', '']);
    });

    it('keeps the order of rows with the same value both ways', () => {
        const rows = [
            { id: 1, value: 'b' },
            { id: 2, value: 'a' },
            { id: 3, value: 'B' },
            { id: 4, value: 'a' },
        ];
        const ids = (sorting: string) => sortRows(rows, columns, sorting).map(({ id }) => id);
        expect(ids('value')).toEqual([2, 4, 1, 3]);
        expect(ids('-value')).toEqual([1, 3, 2, 4]);
    });

    it('leaves the rows alone without a sort, for an unknown one and for a column that does not sort', () => {
        const rows = [{ value: 2 }, { value: 1 }];
        for (const sorting of [UNSORTED, 'gone', 'fixed']) expect(sortRows(rows, columns, sorting)).toBe(rows);
        sortRows(rows, columns, 'value');
        expect(rows).toEqual([{ value: 2 }, { value: 1 }]);
    });

    it('compares times written in different ways', () => {
        const times = ['2026-12-21T10:00:00+08:00', '2026-12-21T03:00:00Z', null];
        const sorted = sortRows(times, [{ key: 'at', value: timeValue }], '-at');
        expect(sorted).toEqual([times[1], times[0], null]);
    });
});

it('goes from ascending to descending to the own order, and starts over on another column', () => {
    expect(nextSorting(UNSORTED, 'name')).toBe('name');
    expect(nextSorting('name', 'name')).toBe('-name');
    expect(nextSorting('-name', 'name')).toBe(UNSORTED);
    expect(nextSorting('-name', 'size')).toBe('size');
});
