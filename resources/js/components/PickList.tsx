import { Fragment, useEffect, useId, useRef, useState, type KeyboardEvent, type ReactNode } from 'react';

import { Check, Search } from '@/components/icons';
import { cn } from '@/lib/cn';
import { formatNumber, shortened } from '@/lib/format';
import type { Tone } from '@/lib/status';

import { ChoiceBadge, type ChoiceMark } from './ChoiceBadge';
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
    /** More words that the search finds it by. */
    words?: string;
    /** A second line under the name, such as the room on a server. */
    detail?: ReactNode;
    /** After the name, such as a number that needs a look. */
    mark?: ReactNode;
    /** Items of one group stand together under its name. */
    group?: string;
    current?: boolean;
    disabled?: boolean;
    /** The one that Sokmo suggests, or one that is new. */
    badge?: ChoiceMark;
}

/** A longer list is cut, and says so. */
const MOST = 50;

/** As many letters of a site or a server as fit beside its mark. */
const PLACE = 27;

/** Letters typed within this time belong to one word. */
const WORD_MS = 600;

/** The first items, with the current one always among them. */
function cut(items: PickItem[]): PickItem[] {
    const at = items.findIndex((item) => item.current);
    return at < MOST ? items.slice(0, MOST) : [...items.slice(0, MOST - 1), items[at]];
}

/** The best matches can be of several groups. Each group still stands together, the best one first. */
function grouped(items: PickItem[]): PickItem[] {
    const groups = new Map<string | undefined, PickItem[]>();
    for (const item of items) {
        const group = groups.get(item.group);
        if (group) group.push(item);
        else groups.set(item.group, [item]);
    }
    return [...groups.values()].flat();
}

/** Scrolls only the list, never the sheet or the page around it, and leaves a row free on both sides. */
function reveal(list: HTMLElement, row: HTMLElement, middle: boolean): void {
    const top = row.offsetTop;
    const spare = list.clientHeight - row.offsetHeight;
    if (middle) list.scrollTop = top - spare / 2;
    else if (top - row.offsetHeight < list.scrollTop) list.scrollTop = top - row.offsetHeight;
    else if (top + row.offsetHeight > list.scrollTop + spare) list.scrollTop = top + row.offsetHeight - spare;
}

interface PickListProps {
    label: string;
    placeholder: string;
    searchable: boolean;
    /** In the sheet of a phone: rows for a finger. */
    sheet: boolean;
    /** The hint stands below the name, for sites and servers. */
    places?: boolean;
    /** What the list shows for what was typed, best first. */
    find: (query: string) => PickItem[];
    /** In place of the items while they load, or when they did not. */
    status?: ReactNode;
    /** Under the last item. */
    note?: ReactNode;
    onPick: (item: PickItem) => void;
    onClose: () => void;
}

/** The choices of a Picker, filtered as you type. ↑ ↓ Home End move, Enter picks, Esc and Tab close. */
export function PickList({
    label,
    placeholder,
    searchable,
    sheet,
    places = false,
    find,
    status,
    note,
    onPick,
    onClose,
}: PickListProps) {
    const [query, setQuery] = useState('');
    /** Null until someone moves: then it is the best match, or the current item. */
    const [picked, setPicked] = useState<string | null>(null);
    const boxRef = useRef<HTMLDivElement>(null);
    const searchRef = useRef<HTMLInputElement>(null);
    const listRef = useRef<HTMLDivElement>(null);
    const word = useRef({ text: '', at: 0 });
    /** The pointer chooses a row where it is. Only keys and a search move the list. */
    const follow = useRef<'open' | 'keys' | 'pointer'>('open');
    const id = useId();

    const stacked = sheet || places;
    const typed = query.trim() !== '';
    const found = grouped(find(query));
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
        if (!row || !listRef.current || follow.current === 'pointer') return;
        reveal(listRef.current, row, follow.current === 'open');
        follow.current = 'keys';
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
        follow.current = 'keys';
        const spelling = word.current.text !== '' && event.timeStamp - word.current.at < WORD_MS;
        const inSearch = event.target === searchRef.current;
        const letter = event.key.length === 1 && !event.ctrlKey && !event.metaKey && !event.altKey;
        if (event.key === 'ArrowDown') move(1);
        else if (event.key === 'ArrowUp') move(-1);
        else if (event.key === 'Home' && !inSearch) setPicked(free[0]?.value ?? null);
        else if (event.key === 'End' && !inSearch) setPicked(free.at(-1)?.value ?? null);
        else if (event.key === 'Enter' || (event.key === ' ' && !inSearch && !spelling)) {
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
                const text = (spelling ? word.current.text : '') + event.key.toLowerCase();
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
                <div className={cn('relative shrink-0', sheet ? 'pb-3' : 'border-b border-line p-1.5')}>
                    <Search
                        size={14}
                        aria-hidden="true"
                        className={cn(
                            'pointer-events-none absolute text-fg-2',
                            sheet ? 'top-[15px] left-3' : 'top-[15px] left-4',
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
                            follow.current = 'keys';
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
                    'relative min-h-0 overflow-y-auto overscroll-contain outline-none',
                    sheet
                        ? '-mx-2 pb-[max(0.5rem,var(--keyboard,0px),env(safe-area-inset-bottom))]'
                        : places
                          ? 'max-h-[340px] p-1'
                          : 'max-h-72 p-1',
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
                                onMouseMove={() => {
                                    follow.current = 'pointer';
                                    if (!item.disabled) setPicked(item.value);
                                }}
                                onClick={() => !item.disabled && onPick(item)}
                                className={cn(
                                    'flex items-center gap-2 rounded-md px-2.5',
                                    sheet
                                        ? 'min-h-12 gap-3 py-2 text-[14px]'
                                        : places
                                          ? 'min-h-11 gap-3 py-1.5 text-[12.5px]'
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
                                    className={cn(
                                        'flex min-w-0 flex-1',
                                        stacked ? 'flex-col' : 'items-baseline gap-3',
                                        Boolean(item.detail) && !stacked && 'flex-wrap gap-y-1 py-0.5',
                                    )}
                                >
                                    <span
                                        title={item.label}
                                        className={cn(
                                            sheet ? '[overflow-wrap:anywhere]' : 'truncate',
                                            // The name is what people read, so the hint gives way first.
                                            !stacked &&
                                                (item.badge
                                                    ? 'min-w-0'
                                                    : item.hint && 'max-w-[calc(100%-3.75rem)] shrink-0'),
                                            item.current && 'font-medium',
                                        )}
                                    >
                                        {places && !sheet ? shortened(item.label, PLACE) : item.label}
                                    </span>
                                    {item.badge && !sheet && (
                                        <ChoiceBadge mark={item.badge} className="ml-auto self-center" />
                                    )}
                                    {item.hint && (
                                        <span
                                            title={item.hint}
                                            className={cn(
                                                'text-fg-muted',
                                                sheet && 'text-[12.5px] [overflow-wrap:anywhere]',
                                                places && !sheet && 'truncate text-[11.5px] leading-4',
                                                !stacked &&
                                                    cn(
                                                        'min-w-0 truncate text-right text-[11.5px]',
                                                        !item.badge && 'flex-1',
                                                    ),
                                            )}
                                        >
                                            {item.hint}
                                        </span>
                                    )}
                                    {item.detail && (
                                        <span className={cn('w-full basis-full', sheet && 'mt-1')}>{item.detail}</span>
                                    )}
                                </span>
                                {item.badge && sheet && <ChoiceBadge mark={item.badge} />}
                                {item.mark}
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
                {!status && note && <p className="px-2.5 py-2 text-[11.5px] leading-4 text-fg-muted">{note}</p>}
            </div>
            <p role="status" className="sr-only">
                {typed && `${formatNumber(found.length)} found`}
            </p>
        </div>
    );
}
