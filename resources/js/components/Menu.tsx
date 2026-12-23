import { MoreHorizontal } from '@/components/icons';
import { useEffect, useId, useRef, useState, type ReactNode } from 'react';

import { useSurface } from '@/hooks/useSurface';
import { cn } from '@/lib/cn';

import { Dialog } from './Dialog';
import { Icon, type IconSource } from './Icon';
import { openPicker, type PickOpen } from './PickSurface';

export interface MenuItem {
    label: string;
    icon: IconSource;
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
    /** As tall as the buttons beside it. */
    size?: 'sm' | 'md';
    className?: string;
}

/** What an action looks like in a menu and in a sheet. One that is off still says why. */
export function MenuItemText({ item, lit = false, sheet = false }: { item: MenuItem; lit?: boolean; sheet?: boolean }) {
    const { label, detail, icon, danger, disabled } = item;
    const colour = danger ? 'text-danger-fg' : lit ? 'text-accent-fg' : 'text-fg-2';
    return (
        <>
            <Icon
                name={icon}
                size={sheet ? 18 : 16}
                aria-hidden="true"
                className={cn(
                    detail && 'self-start',
                    !sheet && detail && 'mt-px',
                    disabled ? 'text-fg-subtle' : colour,
                )}
            />
            <span className="flex min-w-0 flex-col gap-0.5">
                <span
                    className={cn(
                        'font-medium',
                        sheet ? 'text-[14px] leading-5' : 'text-[12.5px] leading-[18px]',
                        disabled ? 'text-fg-subtle' : danger ? 'text-danger-fg' : 'text-fg',
                    )}
                >
                    {label}
                </span>
                {detail && (
                    <span
                        className={cn(
                            '[overflow-wrap:anywhere] text-fg-muted',
                            sheet ? 'text-[12.5px] leading-[18px]' : 'text-[11.5px] leading-4',
                        )}
                    >
                        {detail}
                    </span>
                )}
            </span>
        </>
    );
}

/**
 * A ⋯ button with a small menu of actions (WAI-ARIA menu button): Enter,
 * Space or ↓ opens it on the first item, ↑ ↓ Home End move, Esc and a click
 * outside close it and focus goes back to the trigger. On a phone it is a sheet from the bottom.
 */
export function Menu({ label, items, trigger, align = 'end', size = 'sm', className }: MenuProps) {
    const [shown, setShown] = useState<PickOpen>(null);
    const open = shown === 'menu';
    /** Once a sheet has been open, it stays in the page, so that it can slide back out. */
    const hadSheet = useRef(false);
    if (shown === 'sheet') hadSheet.current = true;
    const [active, setActive] = useState(0);
    /** Only a key or the pointer marks an item: a menu that just opened has nothing chosen. */
    const [marked, setMarked] = useState(false);
    const buttonRef = useRef<HTMLButtonElement>(null);
    const menuRef = useRef<HTMLDivElement>(null);
    const id = useId();
    const enabled = items.map((item, index) => (item.disabled ? -1 : index)).filter((index) => index >= 0);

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
                setShown(null);
            }
        };
        document.addEventListener('pointerdown', onDown);
        return () => document.removeEventListener('pointerdown', onDown);
    }, [open]);

    function close(refocus = true) {
        setShown(null);
        if (refocus) {
            buttonRef.current?.focus();
        }
    }

    function move(step: number) {
        const at = enabled.indexOf(active);
        setActive(enabled[(at + step + enabled.length) % enabled.length] ?? 0);
    }

    const menu = useSurface(
        menuRef,
        open && (
            <div
                ref={menuRef}
                id={id}
                role="menu"
                aria-label={label}
                onKeyDown={(event) => {
                    setMarked(true);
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
                    'ui-popover absolute top-[calc(100%+4px)] z-40 flex w-max min-w-56 max-w-80 flex-col rounded-lg border border-line-strong bg-overlay p-1 shadow-[0_8px_24px_-6px_var(--s-shadow-strong)]',
                    align === 'end' ? 'right-0' : 'left-0',
                )}
            >
                {items.map((item, index) => (
                    <button
                        key={item.label}
                        type="button"
                        role="menuitem"
                        tabIndex={index === active ? 0 : -1}
                        disabled={item.disabled}
                        onMouseMove={() => {
                            setMarked(!item.disabled);
                            if (!item.disabled) setActive(index);
                        }}
                        onMouseLeave={() => setMarked(false)}
                        onClick={() => {
                            close();
                            item.onSelect();
                        }}
                        className={cn(
                            'flex min-h-8 items-center gap-2.5 rounded-md px-2.5 py-[7px] text-left outline-none pointer-coarse:min-h-11',
                            marked && index === active && (item.danger ? 'bg-danger-muted' : 'bg-selected'),
                        )}
                    >
                        <MenuItemText item={item} lit={marked && index === active} />
                    </button>
                ))}
            </div>
        ),
        buttonRef,
    );

    return (
        <span className={cn('relative inline-flex', className)}>
            <button
                ref={buttonRef}
                type="button"
                aria-haspopup={shown === 'sheet' ? 'dialog' : 'menu'}
                aria-expanded={shown !== null}
                aria-controls={open ? id : undefined}
                aria-label={trigger ? undefined : label}
                title={trigger ? undefined : label}
                onClick={(event) => {
                    setActive(enabled[0] ?? 0);
                    setMarked(event.detail === 0);
                    setShown(shown ? null : openPicker());
                }}
                onKeyDown={(event) => {
                    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
                        event.preventDefault();
                        setActive(event.key === 'ArrowDown' ? (enabled[0] ?? 0) : (enabled.at(-1) ?? 0));
                        setMarked(true);
                        setShown(openPicker());
                    }
                }}
                className={cn(
                    'ui-press inline-flex shrink-0 items-center justify-center gap-1.5 rounded-md border border-line-strong/70 bg-subtle px-1.5 text-[12px] font-medium text-fg-2 hover:border-line-strong hover:bg-raised hover:text-fg aria-expanded:border-line-strong aria-expanded:text-fg light:bg-panel',
                    size === 'sm'
                        ? 'h-[26px] min-w-[26px] pointer-coarse:h-8 pointer-coarse:min-w-8'
                        : 'h-8 min-w-8 pointer-coarse:h-9 pointer-coarse:min-w-9',
                )}
            >
                {trigger ?? <MoreHorizontal size={14} aria-hidden="true" />}
            </button>
            {menu}
            {hadSheet.current && (
                <Dialog open={shown === 'sheet'} onClose={() => setShown(null)} title={label} closeButton>
                    <ul className="-mx-2 -mt-1 flex flex-col">
                        {items.map((item) => (
                            <li key={item.label}>
                                <button
                                    type="button"
                                    disabled={item.disabled}
                                    onClick={() => {
                                        setShown(null);
                                        item.onSelect();
                                    }}
                                    className="focus-inset flex min-h-12 w-full items-center gap-3 rounded-md px-2.5 py-2.5 text-left transition-colors duration-[120ms] active:bg-hover"
                                >
                                    <MenuItemText item={item} sheet />
                                </button>
                            </li>
                        ))}
                    </ul>
                </Dialog>
            )}
        </span>
    );
}
