import { useState, type ComponentPropsWithRef, type ReactNode } from 'react';

import { useRoomy, useWide } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { plural } from '@/lib/format';

import { Button } from './Button';
import { Dialog } from './Dialog';
import { InFilterSheet } from './FilterTiles';
import { Icon, type IconSource } from './Icon';
import { ChevronDown, ChevronRight, Filter } from './icons';

/*
 * What a page is made of on a phone: rows of two lines that open a sheet from the bottom. Wider screens
 * keep their own layout, so a page asks `useRoomy()` before it uses these.
 */

interface PhoneRowProps extends Omit<ComponentPropsWithRef<'button'>, 'title' | 'about' | 'children'> {
    /** A mark or a tile before the text. */
    lead?: ReactNode;
    title: ReactNode;
    /** At the end of the first line, such as a state or a time. */
    end?: ReactNode;
    /** The second line. */
    line?: ReactNode;
    lineEnd?: ReactNode;
}

/** A row of a list: two lines, and each long text ends in dots. The sheet it opens has the whole. */
export function PhoneRow({ lead, title, end, line, lineEnd, className, ...button }: PhoneRowProps) {
    return (
        <button
            type="button"
            aria-haspopup="dialog"
            {...button}
            className={cn(
                'focus-inset flex min-h-14 w-full items-center gap-3 px-4 py-2.5 text-left transition-colors duration-[120ms] active:bg-hover',
                className,
            )}
        >
            {lead}
            <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                <span className="flex items-center gap-2">
                    <span
                        title={typeof title === 'string' ? title : undefined}
                        className="min-w-0 flex-1 truncate text-[14px] leading-5 font-medium text-fg"
                    >
                        {title}
                    </span>
                    {end && <span className="shrink-0 text-[12px] leading-5 text-fg-muted">{end}</span>}
                </span>
                {(line || lineEnd) && (
                    <span className="flex items-center gap-2 text-[12px] leading-[18px] text-fg-muted">
                        <span title={typeof line === 'string' ? line : undefined} className="min-w-0 flex-1 truncate">
                            {line}
                        </span>
                        {lineEnd && <span className="shrink-0">{lineEnd}</span>}
                    </span>
                )}
            </span>
            <ChevronRight size={16} aria-hidden="true" className="-mr-1 shrink-0 text-fg-subtle" />
        </button>
    );
}

interface Sheet {
    /** The title of the sheet, where the row's own is cut off or not enough. */
    heading?: ReactNode;
    about?: ReactNode;
    /** What the sheet holds. A function gets the way to close it. */
    children?: ReactNode | ((close: () => void) => ReactNode);
}

/** A row with its own sheet. A list of very many rows shares one sheet instead. */
export function SheetRow({ heading, about, children, ...row }: Omit<PhoneRowProps, 'children' | 'onClick'> & Sheet) {
    const [open, setOpen] = useState(false);
    const close = () => setOpen(false);
    return (
        <>
            <PhoneRow {...row} onClick={() => setOpen(true)} />
            <Dialog open={open} onClose={close} title={heading ?? row.title} description={about} closeButton>
                {typeof children === 'function' ? children(close) : children}
            </Dialog>
        </>
    );
}

/** A card that only explains, or that few people need: one row on a phone. */
export function FoldedCard({ icon, className, ...row }: Parameters<typeof SheetRow>[0] & { icon: IconSource }) {
    return (
        <div className={cn('plane min-w-0', className)}>
            <SheetRow
                {...row}
                lead={<Icon name={icon} size={16} className="shrink-0 text-fg-2" />}
                className="rounded-lg"
            />
        </div>
    );
}

/** A callout as one row. What it explains and its button stand in the sheet. */
export function FoldedNotice({
    look,
    icon,
    role,
    title,
    actions,
    children,
}: {
    /** The colours of the callout and of its mark. */
    look: { box: string; chip: string };
    icon: IconSource;
    role?: 'alert' | 'status';
    title: ReactNode;
    actions?: ReactNode;
    children?: ReactNode;
}) {
    const [open, setOpen] = useState(false);
    return (
        <div role={role} className={cn('rounded-lg border', look.box)}>
            <button
                type="button"
                aria-haspopup="dialog"
                onClick={() => setOpen(true)}
                className="focus-inset flex min-h-12 w-full items-center gap-3 rounded-lg px-3 py-2 text-left"
            >
                <span
                    aria-hidden="true"
                    className={cn('grid size-7 shrink-0 place-items-center rounded-md', look.chip)}
                >
                    <Icon name={icon} size={16} />
                </span>
                <span
                    title={typeof title === 'string' ? title : undefined}
                    className="line-clamp-2 min-w-0 flex-1 text-[13px] leading-[18px] font-semibold text-fg"
                >
                    {title}
                </span>
                <ChevronRight size={16} aria-hidden="true" className="shrink-0 text-fg-2" />
            </button>
            <Dialog open={open} onClose={() => setOpen(false)} title={title} closeButton>
                <div className="text-[13px] leading-relaxed text-fg-2 [overflow-wrap:anywhere]">{children}</div>
                {actions && <div className="flex justify-end gap-2">{actions}</div>}
            </Dialog>
        </div>
    );
}

/** The filters of a list. On a phone they wait behind one button; wider screens show them in place. */
export function FilterSheet({
    title,
    about,
    on,
    summary,
    tablet = false,
    done = 'Done',
    onClear,
    children,
}: {
    title: string;
    about?: ReactNode;
    /** How many filters are on. */
    on: number;
    /** What the list shows now, in a few words. With it the button takes the rest of the line. */
    summary?: string;
    /** Also in a sheet on a tablet, for more filters than fit in one line there. */
    tablet?: boolean;
    /** On the button that closes the sheet, such as "Show 14 sites". */
    done?: string;
    onClear?: () => void;
    children: ReactNode;
}) {
    const [open, setOpen] = useState(false);
    const roomy = useRoomy();
    const wide = useWide();
    if (tablet ? wide : roomy) return <>{children}</>;
    const close = () => setOpen(false);
    return (
        <>
            <Button
                variant="default"
                icon={Filter}
                aria-haspopup="dialog"
                aria-label={summary ? `${title}: ${summary}` : on > 0 ? `${title}, ${on} on` : title}
                onClick={() => setOpen(true)}
                className={cn(
                    summary && 'min-w-0 flex-1 shrink! [&>span]:min-w-0 [&>span]:flex-1',
                    on > 0 && 'border-accent-line! bg-accent-muted!',
                )}
            >
                {summary ? (
                    <span className="flex items-center gap-2 text-left">
                        <span className="-my-1 min-w-0 flex-1 truncate py-1">{summary}</span>
                        <ChevronDown size={14} strokeWidth={2} aria-hidden="true" className="shrink-0 text-fg-2" />
                    </span>
                ) : (
                    <>
                        Filter
                        {on > 0 && <span className="num ml-1.5 text-accent-fg">{on}</span>}
                    </>
                )}
            </Button>
            <Dialog open={open} onClose={close} title={title} description={about} closeButton>
                <InFilterSheet value>
                    <div className="-mx-4 flex flex-col sm:-mx-5">{children}</div>
                </InFilterSheet>
                {/* In reach also when a small phone has to scroll the filters. */}
                <div className="sticky bottom-0 -mx-4 -mt-4 -mb-4 flex justify-end gap-2 border-t border-line bg-overlay px-4 py-3 sm:-mx-5 sm:-mb-5 sm:px-5">
                    {on > 0 && onClear && (
                        <Button variant="default" onClick={onClear}>
                            Clear
                        </Button>
                    )}
                    <Button onClick={close}>{done}</Button>
                </div>
            </Dialog>
        </>
    );
}

/** Names and values in a sheet, one line each. */
export function Facts({ children }: { children: ReactNode }) {
    return <dl className="divide-y divide-line-muted border-y border-line text-[13px]">{children}</dl>;
}

export function Fact({ name, children }: { name: string; children: ReactNode }) {
    return (
        <div className="flex items-baseline justify-between gap-4 py-2">
            <dt className="shrink-0 text-fg-muted">{name}</dt>
            <dd className="min-w-0 text-right [overflow-wrap:anywhere] text-fg">{children}</dd>
        </div>
    );
}

/** The rows of a card. A long list shows the first few until someone asks for the rest. */
export function PhoneList<T>({
    rows,
    few = 5,
    noun,
    label,
    children,
}: {
    rows: T[];
    few?: number;
    /** One of the rows, such as "message". */
    noun: string;
    label?: string;
    /** One `<li>`. */
    children: (row: T) => ReactNode;
}) {
    const [whole, setWhole] = useState(false);
    // One hidden row would take the room of the button that shows it.
    const short = !whole && rows.length > few + 1;
    return (
        <>
            <ul aria-label={label} className="divide-y divide-line-muted border-t border-line">
                {(short ? rows.slice(0, few) : rows).map(children)}
            </ul>
            {short && (
                <div className="border-t border-line-muted px-[5px] py-1.5">
                    <Button size="sm" variant="invisible" onClick={() => setWhole(true)}>
                        Show all {plural(rows.length, noun)}
                    </Button>
                </div>
            )}
        </>
    );
}
