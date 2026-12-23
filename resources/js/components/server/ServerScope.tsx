import { router } from '@inertiajs/react';

import { Segmented } from '@/components/Segmented';
import { useFleetCounts } from '@/hooks/useFleetCounts';

export type SharedList = 'sites' | 'backups';

const choices = [
    { value: 'server', label: 'This server' },
    { value: 'all', label: 'All' },
];

/** The same list of all servers, with the same search and filters. */
export function openAll(list: SharedList) {
    // The names are the same on both lists. Groups are not: with more servers there are other ones.
    const query = new URLSearchParams(window.location.search);
    query.delete('group');
    router.visit(query.size > 0 ? `/${list}?${query}` : `/${list}`);
}

/** With one server its list and the list of all are the same. */
export const useHasOthers = () => (useFleetCounts().servers ?? 0) > 1;

/** On a list of one server: the way to the list of all. On a phone it is in the menu of the page. */
export function ServerScope({ list }: { list: SharedList }) {
    return (
        <Segmented
            label="Which servers"
            options={choices}
            value="server"
            filter={false}
            onChange={(next) => next === 'all' && openAll(list)}
        />
    );
}
