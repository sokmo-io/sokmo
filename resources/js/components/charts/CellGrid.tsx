import { router } from '@inertiajs/react';
import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from 'react';

import { useChangedKeys } from '@/hooks/useChanges';
import { cn } from '@/lib/cn';
import type { SiteCellState } from '@/lib/siteState';

import { usePointTip } from './usePointTip';

/*
 * The site health grid: one square per site, coloured by its state
 * (healthy a quiet green, slow amber with a bar, a failed deploy amber with a cross, deploying blue with a half
 * disc, down red with a diamond, no data hollow). On a page's first visit
 * the cells fade in row by row; a ring leaves a cell once when its state
 * changes. Hover or focus shows the site; the arrow keys move
 * (one tab stop for the whole grid), Enter opens the site.
 */

export type CellState = SiteCellState;

export interface Cell {
    id: number | string;
    name: string;
    domain?: string;
    state: CellState;
    /** "Healthy", "Down"… */
    stateLabel: string;
    /** "p95 41 ms", "503 since 09:14". */
    detail?: string;
    href: string;
    /** The site's own icon, shown in rows but not in the grid. */
    mark?: ReactNode;
}

export function CellGrid({
    cells,
    label,
    fill = false,
    className,
}: {
    cells: Cell[];
    label: string;
    /** One row of them takes the whole width: no empty half beside a few. */
    fill?: boolean;
    className?: string;
}) {
    const gridRef = useRef<HTMLDivElement>(null);
    const [active, setActive] = useState(0);
    const { show, hide, tip } = usePointTip();
    const [entering, setEntering] = useState(true);
    // Columns at first paint, so the entrance can stagger row by row (40 ms apart).
    const [cols, setCols] = useState(0);
    const changed = useChangedKeys(Object.fromEntries(cells.map((cell) => [String(cell.id), cell.state])));

    useEffect(() => {
        const timer = window.setTimeout(() => setEntering(false), 700);
        return () => window.clearTimeout(timer);
    }, []);

    useLayoutEffect(() => {
        setCols(columns());
    }, []);

    useEffect(() => {
        if (active > cells.length - 1) setActive(Math.max(0, cells.length - 1));
    }, [cells.length, active]);

    function columns(): number {
        const grid = gridRef.current;
        if (!grid) return 1;
        return getComputedStyle(grid).gridTemplateColumns.split(' ').filter(Boolean).length || 1;
    }

    const showCell = ({ name, domain, stateLabel, detail }: Cell, mark: HTMLElement) =>
        show(mark, name, [domain, stateLabel, detail].filter(Boolean).join(' · '));

    function focusCell(index: number) {
        const button = gridRef.current?.children[index] as HTMLElement | undefined;
        if (button) {
            setActive(index);
            button.focus();
        }
    }

    function onKey(event: KeyboardEvent<HTMLButtonElement>, index: number) {
        const cols = columns();
        const moves: Record<string, number> = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: cols, ArrowUp: -cols };
        if (event.key in moves) {
            const next = index + moves[event.key];
            if (next >= 0 && next < cells.length) {
                event.preventDefault();
                focusCell(next);
            }
        } else if (event.key === 'Home') {
            event.preventDefault();
            focusCell(0);
        } else if (event.key === 'End') {
            event.preventDefault();
            focusCell(cells.length - 1);
        }
    }

    return (
        <div className={cn('min-w-0', className)}>
            <div
                ref={gridRef}
                role="group"
                aria-label={label}
                className={cn(
                    'grid gap-1',
                    fill
                        ? 'ui-cells-fill grid-cols-[repeat(auto-fit,minmax(14px,1fr))]'
                        : 'grid-cols-[repeat(auto-fill,14px)]',
                    entering && 'ui-cells-in',
                )}
                onPointerLeave={hide}
            >
                {cells.map((cell, index) => (
                    <button
                        key={cell.id}
                        type="button"
                        tabIndex={index === active ? 0 : -1}
                        data-state={cell.state === 'ok' ? undefined : cell.state}
                        aria-label={[cell.name, cell.domain, cell.stateLabel, cell.detail].filter(Boolean).join(', ')}
                        style={entering && cols > 0 ? { ['--row' as string]: Math.floor(index / cols) } : undefined}
                        className={cn(
                            // A finger opens a site from its row.
                            'ui-cell min-h-0! min-w-0! rounded-[3px] pointer-coarse:pointer-events-none',
                            changed.has(String(cell.id)) && 'ui-changed',
                        )}
                        onPointerEnter={(e) => e.pointerType !== 'touch' && showCell(cell, e.currentTarget)}
                        onFocus={(e) => {
                            setActive(index);
                            if (e.currentTarget.matches(':focus-visible')) showCell(cell, e.currentTarget);
                        }}
                        onBlur={hide}
                        onKeyDown={(e) => onKey(e, index)}
                        onClick={() => router.visit(cell.href)}
                    />
                ))}
            </div>
            {tip}
        </div>
    );
}
