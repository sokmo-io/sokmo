import { Fragment, useEffect, useId, useRef, useState, type KeyboardEvent, type ReactNode } from 'react';

import { Check, Search } from '@/components/icons';
import { cn } from '@/lib/cn';
import { formatNumber } from '@/lib/format';
import type { Tone } from '@/lib/status';

import { control } from './Field';
import { StatusMark } from './StatusLed';

export interface PickItem {
    value: string;
    label: string;
    /** What tells two of the same name apart: a domain, an address, a state. */
    hint?: string;
    tone?: Tone;
    /** A small picture before the name, such as a provider's logo. */
    icon?: ReactNode;
    /** Items of one group stand together under its name. */
    group?: string;
    current?: boolean;
    disabled?: boolean;
}

/** A longer list is cut, and says so. */
const MOST = 50;

/** Letters typed within this time belong to one word. */
const WORD_MS = 600;

/** The first items, with the current one always among them. */
function cut(items: PickItem[]): PickItem[] {
    const at = items.findIndex((item) => item.current);
    return at < MOST ? items.slice(0, MOST) : [items[at], ...items.slice(0, MOST - 1)];
}

interface PickListProps {
    label: string;
    placeholder: string;
    searchable: boolean;
    /** In the sheet of a phone: rows for a finger, and the search stays at the top. */
    sheet: boolean;
    /** What the list shows for what was typed, best first. */
    find: (query: string) => PickItem[];
    /** In place of the items while they load, or when they did not. */
    status?: ReactNode;
    onPick: (item: PickItem) => void;
    onClose: () => void;
}

/** The choices of a Picker, filtered as you type. ↑ ↓ Home End move, Enter picks, Esc and Tab close. */
export function PickList({ label, placeholder, searchable, sheet, find, status, onPick, onClose }: PickListProps) {
    const [query, setQuery] = useState('');
    /** Null until someone moves: then it is the best match, or the current item. */
    const [picked, setPicked] = useState<string | null>(null);
    const boxRef = useRef<HTMLDivElement>(null);
    const searchRef = useRef<HTMLInputElement>(null);
    const listRef = useRef<HTMLDivElement>(null);
    const word = useRef({ text: '', at: 0 });
    const id = useId();

    const typed = query.trim() !== '';
    const found = find(query);
    const shown = cut(found);
    const more = found.length - shown.length;
    const free = shown.filter((item) => !item.disabled);
    const active =
        free.find((item) => item.value === picked) ?? (typed ? free[0] : free.find((item) => item.current)) ?? null;
    const at = active ? shown.indexOf(active) : -1;

    // A phone shows the list first: its keyboard comes when someone touches the search.
    useEffect(() => {
        if (!sheet) (searchRef.current ?? listRef.current)?.focus({ preventScroll: true });
    }, [sheet]);

    useEffect(() => {
        const row = at < 0 ? null : document.getElementById(`${id}-${at}`);
        // The dialog scrolls to its top as it opens, so this waits for it.
        const frame = window.requestAnimationFrame(() => row?.scrollIntoView({ block: 'nearest' }));
        return () => window.cancelAnimationFrame(frame);
    }, [at, id]);

    // The keyboard of a phone lies over the sheet. The last rows can still be scrolled above it.
    useEffect(() => {
        const view = window.visualViewport;
        if (!sheet || !view) return;
        const measure = () =>
            boxRef.current?.style.setProperty(
                '--keyboard',
                `${Math.max(0, window.innerHeight - view.height - view.offsetTop)}px`,
            );
        view.addEventListener('resize', measure);
        return () => view.removeEventListener('resize', measure);
    }, [sheet]);

    function move(step: number) {
        const from = active ? free.indexOf(active) : step > 0 ? -1 : 0;
        setPicked(free[(from + step + free.length) % free.length]?.value ?? null);
    }

    function onKeyDown(event: KeyboardEvent) {
        const inSearch = event.target === searchRef.current;
        const letter = event.key.length === 1 && !event.ctrlKey && !event.metaKey && !event.altKey;
        if (event.key === 'ArrowDown') move(1);
        else if (event.key === 'ArrowUp') move(-1);
        else if (event.key === 'Home' && !inSearch) setPicked(free[0]?.value ?? null);
        else if (event.key === 'End' && !inSearch) setPicked(free.at(-1)?.value ?? null);
        else if (event.key === 'Enter' || (event.key === ' ' && !inSearch && !word.current.text)) {
            // Never sends the form around it.
            if (active) onPick(active);
        } else if (event.key === 'Escape' && !sheet) {
            event.stopPropagation();
            onClose();
        } else if (letter && !inSearch) {
            if (searchable) {
                setQuery(query + event.key);
                searchRef.current?.focus();
            } else {
                const last = word.current;
                const text = (event.timeStamp - last.at < WORD_MS ? last.text : '') + event.key.toLowerCase();
                word.current = { text, at: event.timeStamp };
                const next = free.find((item) => item.label.toLowerCase().startsWith(text));
                if (next) setPicked(next.value);
            }
        } else {
            // Tab goes on from the button, not from the end of a list that closes.
            if (event.key === 'Tab' && !sheet) onClose();
            return;
        }
        event.preventDefault();
    }

    return (
        <div ref={boxRef} onKeyDown={onKeyDown} className="flex min-h-0 flex-col">
            {searchable && (
                <div
                    className={cn(
                        'relative',
                        sheet ? 'sticky top-0 z-1 -mx-4 bg-overlay px-4 pb-3' : 'shrink-0 border-b border-line p-1.5',
                    )}
                >
                    <Search
                        size={14}
                        aria-hidden="true"
                        className={cn(
                            'pointer-events-none absolute text-fg-2',
                            sheet ? 'top-[15px] left-7' : 'top-[15px] left-4',
                        )}
                    />
                    <input
                        ref={searchRef}
                        type="search"
                        role="combobox"
                        aria-expanded="true"
                        aria-controls={id}
                        aria-activedescendant={at < 0 ? undefined : `${id}-${at}`}
                        aria-label={placeholder}
                        placeholder={placeholder}
                        value={query}
                        autoComplete="off"
                        autoCapitalize="none"
                        spellCheck={false}
                        enterKeyHint="done"
                        onChange={(event) => {
                            setQuery(event.target.value);
                            setPicked(null);
                        }}
                        className={cn(control, 'pl-8')}
                    />
                </div>
            )}
            <div
                ref={listRef}
                id={id}
                role="listbox"
                tabIndex={0}
                aria-label={label}
                aria-activedescendant={at < 0 ? undefined : `${id}-${at}`}
                data-autofocus={sheet ? '' : undefined}
                className={cn(
                    'outline-none',
                    sheet
                        ? '-mx-2 pb-[var(--keyboard,0px)]'
                        : 'max-h-72 min-h-0 overflow-y-auto overscroll-contain p-1',
                )}
            >
                {status ??
                    (shown.length === 0 && (
                        <p className={cn('text-fg-muted', sheet ? 'px-2 py-3 text-[14px]' : 'px-2.5 py-2 text-[12px]')}>
                            No match.
                        </p>
                    ))}
                {!status &&
                    shown.map((item, index) => (
                        <Fragment key={item.value}>
                            {item.group && item.group !== shown[index - 1]?.group && (
                                <p className="lbl px-2.5 pt-2 pb-1">{item.group}</p>
                            )}
                            <div
                                id={`${id}-${index}`}
                                role="option"
                                aria-selected={Boolean(item.current)}
                                aria-disabled={item.disabled || undefined}
                                onMouseMove={() => !item.disabled && setPicked(item.value)}
                                onClick={() => !item.disabled && onPick(item)}
                                className={cn(
                                    'flex items-center gap-2 rounded-md px-2.5',
                                    sheet
                                        ? 'min-h-12 scroll-mt-20 gap-3 py-2 text-[14px]'
                                        : 'min-h-8 py-1 text-[12.5px]',
                                    item.disabled ? 'cursor-not-allowed text-fg-subtle' : 'cursor-pointer text-fg',
                                    index === at && 'bg-selected',
                                )}
                            >
                                {item.icon && (
                                    <span aria-hidden="true" className="shrink-0">
                                        {item.icon}
                                    </span>
                                )}
                                {item.tone && <StatusMark tone={item.tone} size={8} pulse={false} />}
                                <span
                                    className={cn('flex min-w-0 flex-1', sheet ? 'flex-col' : 'items-baseline gap-3')}
                                >
                                    <span
                                        title={item.label}
                                        className={cn(
                                            sheet ? '[overflow-wrap:anywhere]' : 'truncate',
                                            !sheet && item.hint && 'max-w-[70%] shrink-0',
                                            item.current && 'font-medium',
                                        )}
                                    >
                                        {item.label}
                                    </span>
                                    {item.hint && (
                                        <span
                                            title={item.hint}
                                            className={cn(
                                                'min-w-0 truncate text-fg-muted',
                                                sheet ? 'text-[12.5px]' : 'flex-1 text-right text-[11.5px]',
                                            )}
                                        >
                                            {item.hint}
                                        </span>
                                    )}
                                </span>
                                {item.current && (
                                    <Check
                                        size={sheet ? 18 : 14}
                                        aria-hidden="true"
                                        className="shrink-0 text-accent-fg"
                                    />
                                )}
                            </div>
                        </Fragment>
                    ))}
                {!status && more > 0 && (
                    <p className="px-2.5 py-2 text-[11.5px] text-fg-muted">
                        {formatNumber(more)} more, type to find one
                    </p>
                )}
            </div>
            <p role="status" className="sr-only">
                {typed && `${formatNumber(found.length)} found`}
            </p>
        </div>
    );
}
