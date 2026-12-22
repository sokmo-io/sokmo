import { useRef, type ReactNode } from 'react';
import { flushSync } from 'react-dom';

import { Button } from '@/components/Button';
import { Checkbox } from '@/components/Checkbox';
import { ChevronRight } from '@/components/icons';
import type { Selection } from '@/hooks/useSelection';
import { useStuck } from '@/hooks/useStuck';
import { cn } from '@/lib/cn';
import { formatNumber, plural } from '@/lib/format';
import type { SiteGroup } from '@/lib/siteGroups';
import type { SiteStatus } from '@/types/models';

interface GroupSectionProps {
    group: SiteGroup;
    open: boolean;
    onToggle: () => void;
    /** The server of the group does not answer. */
    unreachable?: boolean;
    selection: Selection;
    /** Marks the heading while the keyboard is on it. */
    nav: { 'data-kbd-active'?: true; ref?: (node: HTMLElement | null) => void };
    /** How many of its rows `children` leaves out. */
    left: number;
    onShowAll: () => void;
    children: ReactNode;
}

export const groupHeading = (id: string) => `group-${id}`;

/** One project or server of the list: its line, which stays in view, and its sites while it is open. */
export function GroupSection({
    group,
    open,
    onToggle,
    unreachable,
    selection,
    nav,
    left,
    onShowAll,
    children,
}: GroupSectionProps) {
    const { mark, head, stuck } = useStuck<HTMLDivElement>();
    const section = useRef<HTMLElement>(null);
    const ids = group.sites.map((site) => site.id);
    const down = group.sites.filter((site) => site.status === 'down').length;
    const heading = groupHeading(group.id);
    const picked = selection.on ? ids.filter((id) => selection.chosen.has(id)).length : 0;

    function showAll() {
        flushSync(onShowAll);
        // The button is gone, so the keyboard goes on at the first new row.
        const row = section.current?.querySelectorAll('tbody tr')[ids.length - left];
        row?.querySelector<HTMLElement>('a, input')?.focus({ preventScroll: true });
    }

    function pick(all: boolean) {
        const others = [...selection.chosen].filter((id) => !ids.includes(id));
        selection.set(all ? [...others, ...ids] : others);
    }

    return (
        <section ref={section} aria-labelledby={heading}>
            <div ref={mark} aria-hidden="true" />
            <div
                ref={head}
                className={cn(
                    'table-head top-[var(--stuck-top)] z-10 flex items-center bg-panel transition-shadow duration-150 last:rounded-b-lg',
                    open && '[@media(height>=30rem)]:sticky',
                    stuck && open && 'shadow-stuck',
                )}
            >
                {selection.on && (
                    <label className="grid shrink-0 cursor-pointer place-items-center self-stretch pr-1 pl-4 pointer-coarse:min-w-11">
                        <Checkbox
                            aria-label={`Select ${plural(ids.length, 'site')} of ${group.name}`}
                            checked={picked === ids.length}
                            indeterminate={picked > 0 && picked < ids.length}
                            onCheckedChange={pick}
                        />
                    </label>
                )}
                <h2 id={heading} {...nav} className="kbd-row min-w-0 flex-1">
                    <button
                        type="button"
                        aria-expanded={open}
                        onClick={onToggle}
                        className="flex min-h-11 w-full items-center gap-2.5 px-4 py-2 text-left text-ui focus-inset transition-colors duration-100 hover:bg-hover"
                    >
                        <ChevronRight
                            size={14}
                            aria-hidden="true"
                            className={cn('ui-chevron shrink-0 text-fg-2', open && 'rotate-90')}
                        />
                        <span
                            title={group.name}
                            className="min-w-0 font-semibold text-fg [overflow-wrap:anywhere] max-sm:flex-1 sm:w-64 sm:truncate"
                        >
                            {group.name}
                        </span>
                        <span className="num shrink-0 text-[12px] whitespace-nowrap text-fg-muted sm:w-20">
                            <span className="sr-only">, </span>
                            {plural(group.sites.length, 'site')}
                        </span>
                        {down > 0 && (
                            <span className="num shrink-0 text-[12px] font-medium whitespace-nowrap text-danger-fg">
                                <span className="sr-only">, </span>
                                {formatNumber(down)} down
                            </span>
                        )}
                        {unreachable && (
                            <span className="shrink-0 text-[12px] font-medium text-danger-fg">
                                <span className="sr-only">, </span>
                                unreachable
                            </span>
                        )}
                        <StatusBar group={group} />
                    </button>
                </h2>
            </div>
            {open && (
                <>
                    {children}
                    {left > 0 && (
                        <div className="border-t border-line-muted px-4 py-2">
                            <Button size="sm" variant="invisible" onClick={showAll}>
                                Show all {plural(ids.length, 'site')}
                                <span className="sr-only"> of {group.name}</span>
                            </Button>
                        </div>
                    )}
                </>
            )}
        </section>
    );
}

const parts: Array<[SiteStatus, string]> = [
    ['down', 'bg-cell-bad'],
    ['deploying', 'bg-cell-info'],
    ['waiting', 'bg-cell-off'],
    ['up', 'bg-cell-ok'],
];

/** The words beside it say the same. */
function StatusBar({ group }: { group: SiteGroup }) {
    return (
        <span
            aria-hidden="true"
            className="ml-auto flex h-1.5 w-24 shrink-0 gap-px overflow-hidden rounded-full max-sm:hidden"
        >
            {parts.map(([status, colour]) => {
                const sites = group.sites.filter((site) => site.status === status).length;
                return sites > 0 && <i key={status} className={cn('min-w-1', colour)} style={{ flexGrow: sites }} />;
            })}
        </span>
    );
}
