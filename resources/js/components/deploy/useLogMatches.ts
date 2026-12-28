import { useMemo } from 'react';

import type { LogLine } from '@/types/models';

import { stripAnsi } from './logTokens';

export function useLogMatches(lines: LogLine[], indices: number[], q: string) {
    // Every occurrence of the query, in reading order.
    const matches = useMemo(() => {
        const found: { index: number; nth: number }[] = [];
        if (!q) {
            return found;
        }
        for (const index of indices) {
            const count = countIn(lines[index].msg, q);
            for (let nth = 0; nth < count; nth++) {
                found.push({ index, nth });
            }
        }
        return found;
    }, [indices, lines, q]);

    const matchesPerLine = useMemo(() => {
        const map = new Map<number, number>();
        for (const match of matches) {
            map.set(match.index, (map.get(match.index) ?? 0) + 1);
        }
        return map;
    }, [matches]);

    return { matches, matchesPerLine };
}

function countIn(text: string, query: string): number {
    if (!query) {
        return 0;
    }
    const haystack = stripAnsi(text).toLowerCase();
    let count = 0;
    let from = 0;
    for (;;) {
        const at = haystack.indexOf(query, from);
        if (at === -1) {
            return count;
        }
        count++;
        from = at + query.length;
    }
}
