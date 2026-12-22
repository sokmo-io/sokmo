import { router } from '@inertiajs/react';
import { ChevronDown } from '@/components/icons';
import { useEffect, useId, useRef, useState } from 'react';

import { cn } from '@/lib/cn';
import type { Tone } from '@/lib/status';

import { StatusMark } from './StatusLed';

export interface SwitchItem {
    label: string;
    href: string;
    tone?: Tone;
    hint?: string;
    current?: boolean;
}

/**
 * A ▾ after a breadcrumb that opens a 280px list of its siblings (other
 * sites, other deploys), filtered as you type. ↑ ↓ move, Enter goes, Esc
 * closes and focus returns to the ▾.
 */
export function CrumbSwitcher({
    label,
    items,
    placeholder,
}: {
    label: string;
    items: SwitchItem[];
    placeholder: string;
}) {
    const [open, setOpen] = useState(false);
    const [query, setQuery] = useState('');
    const [active, setActive] = useState(0);
    const buttonRef = useRef<HTMLButtonElement>(null);
    const boxRef = useRef<HTMLDivElement>(null);
    const listId = useId();

    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    const shown = items
        .filter((item) => words.every((word) => [item.label, item.hint].join(' ').toLowerCase().includes(word)))
        .slice(0, 50);
    const at = Math.min(active, Math.max(shown.length - 1, 0));

    useEffect(() => {
        if (!open) {
            return;
        }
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
        setQuery('');
        buttonRef.current?.focus();
    }

    return (
        <span className="relative inline-flex">
            <button
                ref={buttonRef}
                type="button"
                aria-haspopup="listbox"
                aria-expanded={open}
                aria-label={label}
                title={label}
                onClick={() => {
                    setActive(
                        Math.max(
                            0,
                            items.findIndex((item) => item.current),
                        ),
                    );
                    setOpen(!open);
                }}
                className="tap-compact grid size-6 shrink-0 place-items-center rounded-sm text-fg-subtle transition-colors duration-[120ms] hover:bg-hover hover:text-fg aria-expanded:bg-hover aria-expanded:text-fg max-lg:size-8 max-lg:rounded-md max-lg:border max-lg:border-line pointer-coarse:size-8"
            >
                <ChevronDown size={13} strokeWidth={2} aria-hidden="true" />
            </button>
            {open && (
                <div
                    ref={boxRef}
                    className="ui-popover origin-top-left max-lg:fixed max-lg:inset-x-4 max-lg:top-[calc(var(--stuck-top)+0.5rem)] max-lg:w-auto lg:absolute lg:top-[calc(100%+4px)] lg:left-0 z-40 flex w-[min(280px,calc(100vw-2rem))] flex-col rounded-lg border border-line-strong bg-overlay shadow-[0_8px_24px_-6px_var(--s-shadow-strong)]"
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
                        autoFocus
                        role="combobox"
                        aria-expanded="true"
                        aria-controls={listId}
                        aria-activedescendant={shown[at] ? `${listId}-${at}` : undefined}
                        aria-label={placeholder}
                        placeholder={placeholder}
                        value={query}
                        onChange={(event) => {
                            setQuery(event.target.value);
                            setActive(0);
                        }}
                        onKeyDown={(event) => {
                            if (event.key === 'ArrowDown') {
                                event.preventDefault();
                                setActive((at + 1) % Math.max(shown.length, 1));
                            } else if (event.key === 'ArrowUp') {
                                event.preventDefault();
                                setActive((at - 1 + shown.length) % Math.max(shown.length, 1));
                            } else if (event.key === 'Enter' && shown[at]) {
                                event.preventDefault();
                                setOpen(false);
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
                        {shown.length === 0 && <p className="px-2.5 py-2 text-[12px] text-fg-muted">No match.</p>}
                        {shown.map((item, index) => (
                            <div
                                key={item.href}
                                id={`${listId}-${index}`}
                                role="option"
                                aria-selected={index === at}
                                aria-current={item.current || undefined}
                                onMouseMove={() => setActive(index)}
                                onClick={() => {
                                    setOpen(false);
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
                                        'min-w-0 flex-1 truncate font-mono text-[12px]',
                                        item.current ? 'font-medium text-fg' : 'text-fg',
                                    )}
                                >
                                    {item.label}
                                </span>
                                {item.hint && (
                                    <span
                                        title={item.hint}
                                        className="max-w-[55%] truncate font-mono text-[10.5px] text-fg-subtle"
                                    >
                                        {item.hint}
                                    </span>
                                )}
                            </div>
                        ))}
                    </div>
                </div>
            )}
        </span>
    );
}
