import { useRef, type ReactNode } from 'react';
import { flushSync } from 'react-dom';

import { Button } from '@/components/Button';
import { Checkbox } from '@/components/Checkbox';
import { ChevronRight } from '@/components/icons';
import type { Selection } from '@/hooks/useSelection';
import { useStuck } from '@/hooks/useStuck';
import { cn } from '@/lib/cn';
import { plural } from '@/lib/format';
import type { Group } from '@/lib/groups';
import type { PublicId } from '@/types/models';

interface GroupSectionProps {
    group: Group<{ id: PublicId }>;
    /** One of its rows, such as "site". */
    noun: string;
    open: boolean;
    onToggle: () => void;
    /** What is wrong in it, in a few words each. */
    notes: Array<{ text: string; tone: 'bad' | 'warn' } | false>;
    /** The colours of its rows, as many as there are of each. The notes say the same. */
    bar: Array<[colour: string, rows: number]>;
    /** Where rows can be chosen, the whole group can be too. */
    selection?: Selection;
    /** Marks the heading while the keyboard is on it. */
    nav: { 'data-kbd-active'?: true; ref?: (node: HTMLElement | null) => void };
    /** How many of its rows `children` leaves out. */
    left: number;
    onShowAll: () => void;
    children: ReactNode;
}

const FEW_ROWS = 8;

export const groupHeading = (id: string) => `group-${id}`;

/** One project or server of the list: its line, which stays in view, and its rows while it is open. */
export function GroupSection({
    group,
    noun,
    open,
    onToggle,
    notes,
    bar,
    selection,
    nav,
    left,
    onShowAll,
    children,
}: GroupSectionProps) {
    const { mark, head, stuck } = useStuck<HTMLDivElement>();
    const section = useRef<HTMLElement>(null);
    const ids = group.items.map((item) => item.id);
    const heading = groupHeading(group.id);
    const picked = selection?.on ? ids.filter((id) => selection.chosen.has(id)).length : 0;

    function showAll() {
        flushSync(onShowAll);
        // The button is gone, so the keyboard goes on at the first new row.
        const row = section.current?.querySelectorAll('tbody tr, [data-row]')[ids.length - left];
        row?.querySelector<HTMLElement>('a, input')?.focus({ preventScroll: true });
    }

    function pick(all: boolean) {
        if (!selection) return;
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
                    // On a phone a few rows never lose sight of their heading, and many headings would fill the screen.
                    ids.length <= FEW_ROWS && 'max-sm:static!',
                    stuck && open && 'shadow-stuck',
                )}
            >
                {selection?.on && (
                    <label className="grid shrink-0 cursor-pointer place-items-center self-stretch pr-1 pl-4 pointer-coarse:min-w-11">
                        <Checkbox
                            aria-label={`Select ${plural(ids.length, noun)} of ${group.name}`}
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
                        {/* On a phone the notes go under a name that leaves no room beside it. */}
                        <span className="min-w-0 flex-1 flex-wrap items-baseline gap-x-2.5 max-sm:flex sm:contents">
                            <span
                                title={group.name}
                                className="min-w-0 font-semibold text-fg [overflow-wrap:anywhere] max-sm:flex-auto sm:w-64 sm:truncate"
                            >
                                {group.name}
                            </span>
                            <span className="nums shrink-0 text-[12px] whitespace-nowrap text-fg-muted sm:w-20">
                                <span className="sr-only">, </span>
                                {plural(ids.length, noun)}
                            </span>
                            {notes.map(
                                (note) =>
                                    note && (
                                        <span
                                            key={note.text}
                                            className={cn(
                                                'nums shrink-0 text-[12px] font-medium whitespace-nowrap',
                                                note.tone === 'bad' ? 'text-danger-fg' : 'text-attention-fg',
                                            )}
                                        >
                                            <span className="sr-only">, </span>
                                            {note.text}
                                        </span>
                                    ),
                            )}
                        </span>
                        <span
                            aria-hidden="true"
                            className="ml-auto flex h-1.5 w-24 shrink-0 gap-px overflow-hidden rounded-full max-sm:hidden"
                        >
                            {bar.map(
                                ([colour, rows]) =>
                                    rows > 0 && (
                                        <i key={colour} className={cn('min-w-1', colour)} style={{ flexGrow: rows }} />
                                    ),
                            )}
                        </span>
                    </button>
                </h2>
            </div>
            {open && (
                <>
                    {children}
                    {left > 0 && (
                        <div className="border-t border-line-muted px-4 py-2">
                            <Button size="sm" variant="invisible" onClick={showAll}>
                                Show all {plural(ids.length, noun)}
                                <span className="sr-only"> of {group.name}</span>
                            </Button>
                        </div>
                    )}
                </>
            )}
        </section>
    );
}
