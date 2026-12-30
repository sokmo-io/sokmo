import { useCallback, useMemo, useState } from 'react';

import type { LogLine } from '@/types/models';

import { lineNumber, type LineRange } from './logLines';

export type Level = 'all' | 'warn' | 'err';

/** Only a part of the lines, picked outside the viewer. It stands as a chip among the tools. */
export interface LogPick {
    /** The same while lines come and the label follows them. */
    id: string;
    /** The numbers of its lines. */
    only: ReadonlySet<number>;
    label: string;
    /** They are all one message, so none of them is folded away. */
    same: boolean;
    clear: () => void;
}

export interface Counts {
    all: number;
    warn: number;
    err: number;
}

/** Filters the lines and the waiting count by level and the part the reader picked. */
export function useLogFilter(
    all: LogLine[],
    lines: LogLine[],
    pick: LogPick | null,
    known?: Counts,
    errorLine?: number | null,
) {
    const [level, setLevel] = useState<Level>('all');
    const waiting = useMemo(
        () =>
            all
                .slice(lines.length)
                .filter((line) => (level === 'all' || line.kind === level) && (!pick || pick.only.has(line.n ?? 0)))
                .length,
        [all, lines.length, level, pick],
    );
    const counted = useMemo(() => {
        let warn = 0;
        let err = 0;
        for (const line of all) {
            if (line.kind === 'warn') warn++;
            if (line.kind === 'err') err++;
        }
        return { all: all.length, warn, err };
    }, [all]);
    const counts = known ?? counted;

    const indices = useMemo(
        () =>
            lines.flatMap((line, index) =>
                (level === 'all' || line.kind === level) && (!pick || pick.only.has(lineNumber(lines, index)))
                    ? [index]
                    : [],
            ),
        [lines, level, pick],
    );
    const firstError = useMemo(() => {
        const first = all.findIndex((line) => line.kind === 'err');
        return errorLine ?? (first >= 0 ? lineNumber(all, first) : null);
    }, [all, errorLine]);
    const levels: { key: Level; label: string; count: number }[] = [
        { key: 'all', label: 'All', count: counts.all },
        { key: 'warn', label: 'Warnings', count: counts.warn },
        { key: 'err', label: 'Errors', count: counts.err },
    ];

    const showRange = useCallback(
        (clamped: LineRange) => {
            // A line the level filter hides can't be shown, so the filter steps aside.
            const hidden = all.some((line, index) => {
                const n = lineNumber(all, index);
                return n >= clamped.from && n <= clamped.to && level !== 'all' && line.kind !== level;
            });
            if (hidden) {
                setLevel('all');
            }
            if (pick && !pick.only.has(clamped.from)) pick.clear();
        },
        [all, level, pick],
    );

    return { level, setLevel, levels, counted, indices, waiting, firstError, showRange };
}
