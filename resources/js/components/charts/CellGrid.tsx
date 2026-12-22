import { router } from '@inertiajs/react';
import {
    useEffect,
    useLayoutEffect,
    useRef,
    useState,
    type CSSProperties,
    type KeyboardEvent,
    type ReactNode,
} from 'react';
import { createPortal } from 'react-dom';

import { useSurface } from '@/hooks/useSurface';
import { cn } from '@/lib/cn';

import { Tooltip } from '../Tooltip';

/*
 * The site health grid: one square per site, coloured by its state
 * (healthy muted green, slow amber, deploying blue with moving stripes,
 * down red with a slow breathing glow, no data graphite). On a page's
 * first visit the cells fade in row by row; a cell whose last check changed on a poll
 * shimmers once. Hover or focus shows the site; the arrow keys move
 * (one tab stop for the whole grid), Enter opens the site.
 */

export type CellState = 'ok' | 'warn' | 'bad' | 'info' | 'off';

export interface Cell {
    id: number | string;
    name: string;
    domain?: string;
    state: CellState;
    /** "Healthy", "Down"… */
    stateLabel: string;
    /** "p95 41 ms", "503 since 09:14". */
    detail?: string;
    /** Where it lives (the server). */
    place?: string;
    href: string;
    /** The site's own icon, shown in rows but not in the grid. */
    mark?: ReactNode;
    /** Changes when a new check arrives: the cell shimmers once. */
    stamp?: string | number | null;
}

const stateText: Record<CellState, string> = {
    ok: 'text-success-fg',
    warn: 'text-attention-fg',
    bad: 'text-danger-fg',
    info: 'text-info-fg',
    off: 'text-fg-muted',
};
const stateDot: Record<CellState, string> = {
    ok: 'bg-success-fg',
    warn: 'bg-attention-fg',
    bad: 'bg-danger-fg',
    info: 'bg-info-fg',
    off: 'bg-fg-muted',
};

interface Tip {
    cell: Cell;
    left: number;
    top: number;
}

export function CellGrid({
    cells,
    label,
    size = 'fluid',
    highlight,
    readout = false,
    className,
}: {
    cells: Cell[];
    label: string;
    /** fluid: fills the width, about 20 to a row; small: 14px squares. */
    size?: 'fluid' | 'small';
    highlight?: number | string | null;
    /** A line under the grid that names the hovered site, with the keys. */
    readout?: boolean;
    className?: string;
}) {
    const gridRef = useRef<HTMLDivElement>(null);
    const [active, setActive] = useState(0);
    const [tip, setTip] = useState<Tip | null>(null);
    const tipRef = useRef<HTMLDivElement>(null);
    const [entering, setEntering] = useState(true);
    // Columns at first paint, so the entrance can stagger row by row (40 ms apart).
    const [cols, setCols] = useState(0);
    const [fresh, setFresh] = useState<Set<Cell['id']>>(new Set());
    const stamps = useRef<Map<Cell['id'], Cell['stamp']>>(new Map());

    useEffect(() => {
        const timer = window.setTimeout(() => setEntering(false), 700);
        return () => window.clearTimeout(timer);
    }, []);

    // A new check on a poll: mark the cells whose stamp moved, for one shimmer.
    useLayoutEffect(() => {
        const changed = new Set<Cell['id']>();
        for (const cell of cells) {
            const before = stamps.current.get(cell.id);
            if (stamps.current.has(cell.id) && before !== cell.stamp && cell.stamp != null) {
                changed.add(cell.id);
            }
            stamps.current.set(cell.id, cell.stamp);
        }
        if (changed.size > 0) {
            setFresh(changed);
            const timer = window.setTimeout(() => setFresh(new Set()), 700);
            return () => window.clearTimeout(timer);
        }
    }, [cells]);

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

    function show(index: number, element: HTMLElement) {
        const rect = element.getBoundingClientRect();
        setTip({ cell: cells[index], left: rect.left + rect.width / 2, top: rect.top });
    }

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

    const shown = tip?.cell;
    const tipLeft = tip ? Math.min(Math.max(tip.left, 90), window.innerWidth - 90) : 0;
    const surface = useSurface(
        tipRef,
        tip &&
            createPortal(
                <Tooltip
                    ref={tipRef}
                    className="ui-tip -translate-x-1/2 -translate-y-full"
                    style={
                        {
                            left: tipLeft,
                            top: tip.top - 8,
                            '--tip-origin': `calc(50% + ${tip.left - tipLeft}px) 100%`,
                        } as CSSProperties
                    }
                >
                    <span className="block truncate" title={tip.cell.name}>
                        {tip.cell.name}
                    </span>
                    <small className="mt-0.5 block font-mono text-[10.5px] text-fg-muted">
                        {[
                            tip.cell.domain,
                            tip.cell.stateLabel,
                            tip.cell.detail,
                            size === 'small' ? null : tip.cell.place,
                        ]
                            .filter(Boolean)
                            .join(' · ')}
                    </small>
                </Tooltip>,
                document.body,
            ),
    );

    return (
        <div className={cn('min-w-0', className)}>
            <div
                ref={gridRef}
                role="group"
                aria-label={label}
                className={cn(
                    'grid max-lg:grid-cols-[repeat(auto-fill,minmax(44px,1fr))]',
                    size === 'fluid'
                        ? 'gap-1.5 lg:grid-cols-[repeat(auto-fill,minmax(24px,1fr))] lg:pointer-coarse:grid-cols-[repeat(auto-fill,minmax(44px,1fr))]'
                        : 'lg:grid-cols-[repeat(auto-fill,14px)] lg:pointer-coarse:grid-cols-[repeat(auto-fill,minmax(44px,1fr))] gap-1',
                    entering && 'ui-cells-in',
                )}
                onPointerLeave={() => setTip(null)}
            >
                {cells.map((cell, index) => (
                    <button
                        key={cell.id}
                        type="button"
                        tabIndex={index === active ? 0 : -1}
                        data-state={cell.state === 'ok' ? undefined : cell.state}
                        data-hl={highlight === cell.id ? '' : undefined}
                        data-fresh={fresh.has(cell.id) ? '' : undefined}
                        aria-label={[cell.name, cell.domain, cell.stateLabel, cell.detail].filter(Boolean).join(', ')}
                        style={entering && cols > 0 ? { ['--row' as string]: Math.floor(index / cols) } : undefined}
                        className={cn('ui-cell', size === 'small' && 'rounded-[3px]')}
                        onPointerEnter={(e) => e.pointerType !== 'touch' && show(index, e.currentTarget)}
                        onFocus={(e) => {
                            setActive(index);
                            if (e.currentTarget.matches(':focus-visible')) show(index, e.currentTarget);
                        }}
                        onBlur={() => setTip(null)}
                        onKeyDown={(e) => onKey(e, index)}
                        onClick={() => router.visit(cell.href)}
                    />
                ))}
            </div>
            {readout && (
                <div
                    aria-hidden="true"
                    className="mt-3 flex h-[34px] items-center gap-2.5 rounded-md border border-dashed border-line-strong/70 px-2.5 font-mono text-[11.5px] text-fg-subtle"
                >
                    {shown ? (
                        <>
                            <b className="truncate font-sans text-[12.5px] font-medium text-fg" title={shown.name}>
                                {shown.name}
                            </b>
                            {shown.domain && (
                                <span className="truncate" title={shown.domain}>
                                    {shown.domain}
                                </span>
                            )}
                            <span className={cn('inline-flex shrink-0 items-center gap-1.5', stateText[shown.state])}>
                                <i className={cn('size-1.5 rounded-full', stateDot[shown.state])} />
                                {shown.stateLabel}
                            </span>
                            {shown.detail && <span className="truncate">{shown.detail}</span>}
                            {shown.place && <span className="ml-auto shrink-0 max-sm:hidden">{shown.place}</span>}
                        </>
                    ) : (
                        <>
                            <span className="hidden pointer-coarse:block">Tap a site to open it</span>
                            <span title="Hover a cell to see the site" className="truncate pointer-coarse:hidden">
                                Hover a cell to see the site
                            </span>
                            <span className="ml-auto shrink-0 max-sm:hidden pointer-coarse:hidden">
                                ← → to move · Enter to open
                            </span>
                        </>
                    )}
                </div>
            )}
            {surface}
        </div>
    );
}
