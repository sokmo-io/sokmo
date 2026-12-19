import { MoreHorizontal } from '@/components/icons';
import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from 'react';

import { cn } from '@/lib/cn';

export interface MenuItem {
    label: string;
    /** One line under the label saying what it does ("Sites are down for about 40 s"). */
    detail?: string;
    onSelect: () => void;
    /** Red text: removes or breaks something. */
    danger?: boolean;
    disabled?: boolean;
}

interface MenuProps {
    /** Spoken name of the trigger, e.g. "More actions for #ops". */
    label: string;
    items: MenuItem[];
    /** The trigger's content; a ⋯ icon by default. */
    trigger?: ReactNode;
    align?: 'start' | 'end';
    className?: string;
}

/**
 * A ⋯ button with a small menu of actions (WAI-ARIA menu button): Enter,
 * Space or ↓ opens it on the first item, ↑ ↓ Home End move, Esc and a click
 * outside close it and focus goes back to the trigger.
 */
export function Menu({ label, items, trigger, align = 'end', className }: MenuProps) {
    const [open, setOpen] = useState(false);
    const [active, setActive] = useState(0);
    const buttonRef = useRef<HTMLButtonElement>(null);
    const menuRef = useRef<HTMLDivElement>(null);
    const id = useId();
    const enabled = items.map((item, index) => (item.disabled ? -1 : index)).filter((index) => index >= 0);

    // Keep the menu on screen: shift it sideways when its edge would leave the viewport (a phone, a trigger at the left).
    const [shift, setShift] = useState(0);
    useLayoutEffect(() => {
        if (!open || !menuRef.current) {
            setShift(0);
            return;
        }
        const rect = menuRef.current.getBoundingClientRect();
        const margin = 8;
        if (rect.left < margin) {
            setShift(margin - rect.left);
        } else if (rect.right > window.innerWidth - margin) {
            setShift(window.innerWidth - margin - rect.right);
        }
    }, [open]);

    useEffect(() => {
        if (!open) {
            return;
        }
        menuRef.current?.querySelectorAll<HTMLElement>('[role="menuitem"]')[active]?.focus();
    }, [open, active]);

    useEffect(() => {
        if (!open) {
            return;
        }
        const onDown = (event: PointerEvent) => {
            const target = event.target as Node;
            if (!menuRef.current?.contains(target) && !buttonRef.current?.contains(target)) {
                setOpen(false);
            }
        };
        document.addEventListener('pointerdown', onDown);
        return () => document.removeEventListener('pointerdown', onDown);
    }, [open]);

    function close(refocus = true) {
        setOpen(false);
        if (refocus) {
            buttonRef.current?.focus();
        }
    }

    function move(step: number) {
        const at = enabled.indexOf(active);
        setActive(enabled[(at + step + enabled.length) % enabled.length] ?? 0);
    }

    return (
        <span className={cn('relative inline-flex', className)}>
            <button
                ref={buttonRef}
                type="button"
                aria-haspopup="menu"
                aria-expanded={open}
                aria-controls={open ? id : undefined}
                aria-label={trigger ? undefined : label}
                title={trigger ? undefined : label}
                onClick={() => {
                    setActive(enabled[0] ?? 0);
                    setOpen(!open);
                }}
                onKeyDown={(event) => {
                    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
                        event.preventDefault();
                        setActive(event.key === 'ArrowDown' ? (enabled[0] ?? 0) : (enabled.at(-1) ?? 0));
                        setOpen(true);
                    }
                }}
                className="ui-press inline-flex h-[26px] min-w-[26px] items-center justify-center gap-1.5 rounded-md border border-line-strong/70 bg-subtle px-1.5 text-[12px] font-medium text-fg-2 hover:border-line-strong hover:bg-raised hover:text-fg aria-expanded:border-line-strong aria-expanded:text-fg light:bg-panel pointer-coarse:h-10 pointer-coarse:min-w-10"
            >
                {trigger ?? <MoreHorizontal size={14} aria-hidden="true" />}
            </button>
            {open && (
                <div
                    ref={menuRef}
                    id={id}
                    role="menu"
                    aria-label={label}
                    onKeyDown={(event) => {
                        if (event.key === 'ArrowDown') {
                            event.preventDefault();
                            move(1);
                        } else if (event.key === 'ArrowUp') {
                            event.preventDefault();
                            move(-1);
                        } else if (event.key === 'Home') {
                            event.preventDefault();
                            setActive(enabled[0] ?? 0);
                        } else if (event.key === 'End') {
                            event.preventDefault();
                            setActive(enabled.at(-1) ?? 0);
                        } else if (event.key === 'Escape') {
                            event.preventDefault();
                            event.stopPropagation();
                            close();
                        } else if (event.key === 'Tab') {
                            close(false);
                        }
                    }}
                    className={cn(
                        'ui-popover absolute top-[calc(100%+4px)] z-40 flex min-w-56 max-w-80 flex-col rounded-lg border border-line-strong bg-overlay p-1 shadow-[0_8px_24px_-6px_var(--s-shadow-strong)]',
                        // It grows out of the trigger's corner.
                        align === 'end' ? 'right-0 origin-top-right' : 'left-0 origin-top-left',
                    )}
                    style={shift ? { translate: `${shift}px 0` } : undefined}
                >
                    {items.map((item, index) => (
                        <button
                            key={item.label}
                            type="button"
                            role="menuitem"
                            tabIndex={index === active ? 0 : -1}
                            disabled={item.disabled}
                            onMouseMove={() => !item.disabled && setActive(index)}
                            onClick={() => {
                                close();
                                item.onSelect();
                            }}
                            className={cn(
                                'flex flex-col items-start gap-0.5 rounded-md px-2.5 py-1.5 text-left outline-none focus-visible:bg-selected focus-visible:shadow-[inset_2px_0_0_var(--color-accent-fg)] disabled:opacity-45',
                                index === active && (item.danger ? 'bg-danger-muted' : 'bg-selected'),
                            )}
                        >
                            <span
                                className={cn('text-[12.5px] font-medium', item.danger ? 'text-danger-fg' : 'text-fg')}
                            >
                                {item.label}
                            </span>
                            {item.detail && <span className="text-[11.5px] text-fg-muted">{item.detail}</span>}
                        </button>
                    ))}
                </div>
            )}
        </span>
    );
}
