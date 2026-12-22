import { router } from '@inertiajs/react';
import { Check, ChevronDown } from '@/components/icons';
import { Fragment, useEffect, useId, useRef, useState, type ReactNode } from 'react';

import { useSurface } from '@/hooks/useSurface';
import { cn } from '@/lib/cn';
import { formatNumber } from '@/lib/format';
import type { Tone } from '@/lib/status';

import { StatusMark } from './StatusLed';

export interface SwitchItem {
    label: string;
    href: string;
    tone?: Tone;
    hint?: string;
    current?: boolean;
    /** Items of one group stand together under its name. */
    group?: string;
}

export interface Switcher {
    label: string;
    placeholder: string;
    /** What the list shows for what was typed, best first. */
    find: (query: string) => SwitchItem[];
    /** In place of the items while they load, or when they did not. */
    status?: ReactNode;
    /** The pointer or the focus reached the button, or it opens. */
    onNear?: () => void;
}

/** A longer list is cut, and says so. */
const MOST = 50;

/** The first items, with the current one always among them. */
function cut(items: SwitchItem[]): SwitchItem[] {
    const at = items.findIndex((item) => item.current);
    return at < MOST ? items.slice(0, MOST) : [items[at], ...items.slice(0, MOST - 1)];
}

/**
 * A ▾ after a breadcrumb that opens a 280px list of its siblings (other
 * sites, other deploys), filtered as you type. ↑ ↓ move, Enter goes, Esc
 * closes and focus returns to the ▾.
 */
export function CrumbSwitcher({ label, placeholder, find, status, onNear }: Switcher) {
    const [open, setOpen] = useState(false);
    const [query, setQuery] = useState('');
    /** Null until someone moves: then it is the best match, or the current item. */
    const [picked, setPicked] = useState<string | null>(null);
    const buttonRef = useRef<HTMLButtonElement>(null);
    const boxRef = useRef<HTMLDivElement>(null);
    const inputRef = useRef<HTMLInputElement>(null);
    const listId = useId();

    const found = open ? find(query) : [];
    const shown = cut(found);
    const more = found.length - shown.length;
    const at = Math.max(
        0,
        shown.findIndex((item) => (picked ? item.href === picked : !query.trim() && item.current)),
    );
    const move = (step: number) => setPicked(shown[(at + step + shown.length) % shown.length]?.href ?? null);

    const active = shown[at]?.href;
    useEffect(() => {
        if (active) document.getElementById(`${listId}-${at}`)?.scrollIntoView({ block: 'nearest' });
    }, [active, at, listId]);

    useEffect(() => {
        if (!open) {
            return;
        }
        inputRef.current?.focus();
        const onDown = (event: PointerEvent) => {
            if (!boxRef.current?.contains(event.target as Node) && !buttonRef.current?.contains(event.target as Node)) {
                setOpen(false);
            }
        };
        document.addEventListener('pointerdown', onDown);
        return () => document.removeEventListener('pointerdown', onDown);
    }, [open]);

    function close() {
        setOpen(false);
        buttonRef.current?.focus();
    }

    const list = useSurface(
        boxRef,
        open && (
            <div
                ref={boxRef}
                className="ui-popover max-lg:fixed max-lg:inset-x-4 max-lg:top-[calc(var(--stuck-top)+0.5rem)] max-lg:w-auto lg:absolute lg:top-[calc(100%+4px)] lg:left-0 z-40 flex w-[min(280px,calc(100vw-2rem))] flex-col rounded-lg border border-line-strong bg-overlay shadow-[0_8px_24px_-6px_var(--s-shadow-strong)]"
                onKeyDown={(event) => {
                    if (event.key === 'Escape') {
                        event.preventDefault();
                        event.stopPropagation();
                        close();
                    } else if (event.key === 'Tab') {
                        // Tab goes on from the ▾, not from the end of a list that closes.
                        close();
                    }
                }}
            >
                <input
                    ref={inputRef}
                    role="combobox"
                    aria-expanded="true"
                    aria-controls={listId}
                    aria-activedescendant={shown[at] ? `${listId}-${at}` : undefined}
                    aria-label={placeholder}
                    placeholder={placeholder}
                    value={query}
                    onChange={(event) => {
                        setQuery(event.target.value);
                        setPicked(null);
                    }}
                    onKeyDown={(event) => {
                        if (event.key === 'ArrowDown') {
                            event.preventDefault();
                            move(1);
                        } else if (event.key === 'ArrowUp') {
                            event.preventDefault();
                            move(-1);
                        } else if (event.key === 'Enter' && shown[at]) {
                            event.preventDefault();
                            close();
                            router.visit(shown[at].href);
                        }
                    }}
                    className="h-9 rounded-t-lg border-b border-line bg-transparent px-3 text-base outline-none placeholder:text-fg-subtle focus-visible:shadow-[inset_0_-1px_0_var(--color-accent-line)] sm:text-[12.5px]"
                />
                <div
                    id={listId}
                    role="listbox"
                    aria-label={label}
                    className="max-h-72 overflow-y-auto p-1 max-lg:max-h-[min(18rem,calc(100dvh-var(--stuck-top)-var(--tabs-height)-4.5rem))]"
                >
                    {status ??
                        (shown.length === 0 && <p className="px-2.5 py-2 text-[12px] text-fg-muted">No match.</p>)}
                    {shown.map((item, index) => (
                        <Fragment key={item.href}>
                            {item.group && item.group !== shown[index - 1]?.group && (
                                <p className="lbl px-2.5 pt-2 pb-1">{item.group}</p>
                            )}
                            <div
                                id={`${listId}-${index}`}
                                role="option"
                                aria-selected={index === at}
                                aria-current={item.current || undefined}
                                onMouseMove={() => setPicked(item.href)}
                                onClick={() => {
                                    close();
                                    router.visit(item.href);
                                }}
                                className={cn(
                                    'flex min-h-8 cursor-pointer items-center gap-2 rounded-md px-2.5 py-1',
                                    index === at && 'bg-selected shadow-[inset_2px_0_0_var(--color-accent-fg)]',
                                )}
                            >
                                {item.tone && <StatusMark tone={item.tone} size={8} pulse={false} />}
                                <span
                                    title={item.label}
                                    className={cn(
                                        'max-w-[75%] shrink-0 truncate font-mono text-[12px]',
                                        item.current ? 'font-medium text-fg' : 'text-fg',
                                    )}
                                >
                                    {item.label}
                                </span>
                                {item.hint && (
                                    <span
                                        title={item.hint}
                                        className="min-w-0 flex-1 truncate text-right font-mono text-[10.5px] text-fg-subtle"
                                    >
                                        {item.hint}
                                    </span>
                                )}
                                {item.current && (
                                    <Check size={14} aria-hidden="true" className="ml-auto shrink-0 text-accent-fg" />
                                )}
                            </div>
                        </Fragment>
                    ))}
                    {more > 0 && (
                        <p className="px-2.5 py-1.5 text-[11.5px] text-fg-subtle">
                            {formatNumber(more)} more, type to find one
                        </p>
                    )}
                </div>
            </div>
        ),
        buttonRef,
    );

    return (
        <span className="relative inline-flex">
            <button
                ref={buttonRef}
                type="button"
                aria-haspopup="listbox"
                aria-expanded={open}
                aria-label={label}
                title={label}
                onPointerEnter={onNear}
                onFocus={onNear}
                onClick={() => {
                    onNear?.();
                    setQuery('');
                    setPicked(null);
                    setOpen(!open);
                }}
                className="tap-compact grid size-6 shrink-0 place-items-center rounded-sm text-fg-subtle transition-colors duration-[120ms] hover:bg-hover hover:text-fg aria-expanded:bg-hover aria-expanded:text-fg max-lg:size-8 max-lg:rounded-md max-lg:border max-lg:border-line pointer-coarse:size-8"
            >
                <ChevronDown size={13} strokeWidth={2} aria-hidden="true" />
            </button>
            {list}
        </span>
    );
}
