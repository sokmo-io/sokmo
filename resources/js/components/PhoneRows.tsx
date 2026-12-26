import { Link } from '@inertiajs/react';
import { useState, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { ChevronRight, ExternalLink } from '@/components/icons';
import { MenuItemText, type MenuItem } from '@/components/Menu';
import { cn } from '@/lib/cn';

interface RowProps {
    name: ReactNode;
    value?: ReactNode;
    /** A second line under the name. */
    note?: ReactNode;
    /** Something is wrong: with the value, or with the note when there is one. */
    bad?: boolean;
    /** The name or the value is a machine's word, such as a domain or a branch. */
    mono?: 'name' | 'value';
    mark?: ReactNode;
    danger?: boolean;
}

const frame =
    'focus-inset flex min-h-12 w-full items-center gap-3 px-4 py-2.5 text-left transition-colors duration-[120ms] active:bg-hover';

/** One row of a list on a phone: a name with its value, one line each. It opens a page or a sheet with the rest. */
export function OpenRow({
    name,
    value,
    note,
    bad = false,
    mono,
    mark,
    danger = false,
    href,
    onClick,
}: RowProps & { href?: string; onClick?: () => void }) {
    const whole = (text: ReactNode) => (typeof text === 'string' ? text : undefined);
    const content = (
        <>
            {mark}
            <span className="min-w-0 flex-1">
                <span className="flex items-baseline gap-3">
                    <span
                        title={whole(name)}
                        className={cn(
                            'truncate leading-5',
                            mono === 'name' ? 'font-mono text-[13px]' : 'text-[14px] font-medium',
                            value ? 'max-w-[65%] shrink-0' : 'min-w-0',
                            danger ? 'text-danger-fg' : 'text-fg',
                        )}
                    >
                        {name}
                    </span>
                    {value && (
                        <span
                            title={whole(value)}
                            className={cn(
                                'min-w-0 flex-1 truncate text-right leading-5',
                                mono === 'value' ? 'font-mono text-[12.5px]' : 'text-[13px]',
                                bad && !note ? 'text-danger-fg' : 'text-fg-muted',
                            )}
                        >
                            {value}
                        </span>
                    )}
                </span>
                {note && (
                    <span
                        title={whole(note)}
                        className={cn('block truncate text-[12px] leading-4', bad ? 'text-danger-fg' : 'text-fg-muted')}
                    >
                        {note}
                    </span>
                )}
            </span>
            <ChevronRight size={16} aria-hidden="true" className="-mr-1 shrink-0 text-fg-subtle" />
        </>
    );
    return href ? (
        <Link href={href} className={frame}>
            {content}
        </Link>
    ) : (
        <button type="button" aria-haspopup="dialog" onClick={onClick} className={frame}>
            {content}
        </button>
    );
}

/** A row that opens a sheet from the bottom. */
export function SettingRow({
    title,
    about,
    done = false,
    children,
    ...row
}: RowProps & {
    /** The heading of the sheet; the name of the row by default. */
    title?: ReactNode;
    about?: ReactNode;
    /** The sheet holds a field that the page saves: it has a Done button, and Enter does the same. */
    done?: boolean;
    children: ReactNode | ((close: () => void) => ReactNode);
}) {
    const [open, setOpen] = useState(false);
    const close = () => setOpen(false);
    return (
        <div>
            <OpenRow {...row} onClick={() => setOpen(true)} />
            <Dialog open={open} onClose={close} title={title ?? row.name} description={about} closeButton={!done}>
                <div
                    className="flex min-w-0 flex-col gap-4 text-[13px]"
                    onKeyDown={(event) => {
                        if (!done || event.key !== 'Enter' || event.defaultPrevented) return;
                        if (!(event.target instanceof HTMLInputElement)) return;
                        event.preventDefault();
                        close();
                    }}
                >
                    {typeof children === 'function' ? children(close) : children}
                    {done && (
                        <div className="flex justify-end">
                            <Button onClick={close}>Done</Button>
                        </div>
                    )}
                </div>
            </Dialog>
        </div>
    );
}

/** A name with its value and nothing to open. A long value takes more lines. */
export function PlainRow({ name, value, mono = false }: { name: ReactNode; value: ReactNode; mono?: boolean }) {
    return (
        <div className="flex min-h-11 items-baseline gap-4 px-4 py-3">
            <span className="shrink-0 text-[14px] leading-5 font-medium text-fg">{name}</span>
            <span
                className={cn(
                    'min-w-0 flex-1 text-right leading-5 text-fg-muted [overflow-wrap:anywhere]',
                    mono ? 'font-mono text-[12.5px]' : 'text-[13px]',
                )}
            >
                {value}
            </span>
        </div>
    );
}

/** Shows the other facts under the header of a place; only a phone folds them. */
export function DetailsToggle({ open, controls, onToggle }: { open: boolean; controls: string; onToggle: () => void }) {
    return (
        <button
            type="button"
            aria-expanded={open}
            aria-controls={controls}
            onClick={onToggle}
            className="group ml-auto inline-flex min-h-8 shrink-0 items-center gap-1.5 rounded-md font-sans text-[12.5px] font-medium hover:text-fg pointer-coarse:min-h-11 sm:hidden"
        >
            Details
            <ChevronRight size={12} aria-hidden="true" className="ui-chevron shrink-0 group-aria-expanded:rotate-90" />
        </button>
    );
}

/** The words that only explain a page, behind a button. */
export function HowThisWorks({ children }: { children: ReactNode }) {
    const [open, setOpen] = useState(false);
    return (
        <div>
            <Button
                variant="invisible"
                icon="help"
                className="-ml-2.5"
                aria-haspopup="dialog"
                onClick={() => setOpen(true)}
            >
                How this works
            </Button>
            <Dialog open={open} onClose={() => setOpen(false)} title="How this works" closeButton>
                <div className="flex flex-col gap-3 text-[13px] leading-relaxed text-fg-muted">{children}</div>
            </Dialog>
        </div>
    );
}

/** What can be done with the thing a sheet is about, one row each. */
export function SheetActions({ items, visit }: { items: MenuItem[]; visit?: { label: string; href: string } }) {
    if (items.length === 0 && !visit) return null;
    return (
        <ul className="divide-y divide-line-muted overflow-hidden rounded-lg border border-line">
            {visit && (
                <li>
                    <a
                        href={visit.href}
                        target="_blank"
                        rel="noreferrer"
                        className="focus-inset flex min-h-12 w-full items-center justify-between gap-3 px-3 py-2 text-[13.5px] leading-5 font-medium text-fg active:bg-hover"
                    >
                        {visit.label}
                        <ExternalLink size={14} aria-hidden="true" className="shrink-0 text-fg-subtle" />
                    </a>
                </li>
            )}
            {items.map((item) => (
                <li key={item.label}>
                    <button
                        type="button"
                        disabled={item.disabled}
                        onClick={item.onSelect}
                        className="focus-inset flex min-h-12 w-full items-center gap-3 px-3 py-2.5 text-left active:bg-hover"
                    >
                        <MenuItemText item={item} sheet />
                    </button>
                </li>
            ))}
        </ul>
    );
}
