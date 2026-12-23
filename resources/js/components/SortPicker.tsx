import { UNSORTED, type Sorting } from '@/lib/sort';

import type { Column } from './DataTable';
import { Picker } from './Picker';

/** On a phone the rows have no heads to sort by, so the order is one of the filters. */
export function SortPicker<T>({
    columns,
    sorting,
    order,
    onSort,
}: {
    columns: Array<Column<T>>;
    sorting: Sorting;
    /** The page's own order in a few words, such as "problems first". */
    order: string;
    onSort: (next: Sorting) => void;
}) {
    const options = [
        { value: UNSORTED, label: `Sorted by ${order}` },
        ...columns.flatMap(({ key, label, value, ways = ['A to Z', 'Z to A'] }) =>
            value
                ? [
                      { value: key, label: `${label}, ${ways[0]}` },
                      { value: `-${key}`, label: `${label}, ${ways[1]}` },
                  ]
                : [],
        ),
    ];
    return (
        <Picker
            label="Sort"
            size="bar"
            value={options.some(({ value }) => value === sorting) ? sorting : UNSORTED}
            options={options}
            searchable={false}
            onChange={onSort}
            className="w-full"
        />
    );
}
