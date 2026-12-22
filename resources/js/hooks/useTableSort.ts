import { useMemo } from 'react';

import { UNSORTED, type Sorting } from '@/lib/sort';

import { usePersistentChoice } from './usePersistentChoice';

/** How a table is sorted, remembered in this browser. `columns` must keep its identity between renders. */
export function useTableSort(
    key: string,
    columns: Array<{ key: string; value?: unknown }>,
): [Sorting, (next: Sorting) => void] {
    const allowed = useMemo(
        () => [UNSORTED, ...columns.filter((column) => column.value).flatMap(({ key }) => [key, `-${key}`])],
        [columns],
    );
    return usePersistentChoice<Sorting>(key, allowed, UNSORTED);
}
