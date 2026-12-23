import { router } from '@inertiajs/react';
import { useRef, useState, type ReactNode } from 'react';

import { ChevronDown } from '@/components/icons';

import { PickList } from './PickList';
import { openPicker, PickSurface, type PickOpen } from './PickSurface';

export interface SwitchItem {
    label: string;
    href: string;
    /** What it looks like, with its state on the corner. A project has none. */
    icon?: ReactNode;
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

/**
 * A ▾ after a name that goes to its siblings (other sites, other deploys), or a button that holds
 * the name itself. The list is the one of a Picker.
 */
export function CrumbSwitcher({
    label,
    placeholder,
    find,
    status,
    onNear,
    className,
    children,
}: Switcher & { className?: string; children?: ReactNode }) {
    const [open, setOpen] = useState<PickOpen>(null);
    const button = useRef<HTMLButtonElement>(null);

    function close() {
        setOpen(null);
        // The sheet gives focus back by itself.
        if (open === 'menu') button.current?.focus();
    }

    return (
        <span className={children ? 'flex' : 'inline-flex'}>
            <button
                ref={button}
                type="button"
                aria-haspopup="listbox"
                aria-expanded={open !== null}
                aria-label={children ? undefined : label}
                title={children ? undefined : label}
                onPointerEnter={onNear}
                onFocus={onNear}
                onClick={() => {
                    onNear?.();
                    setOpen(open ? null : openPicker());
                }}
                className={
                    className ??
                    'tap-compact grid size-6 shrink-0 place-items-center rounded-sm text-fg-subtle transition-colors duration-[120ms] hover:bg-hover hover:text-fg aria-expanded:bg-hover aria-expanded:text-fg max-lg:size-8 max-lg:rounded-md max-lg:border max-lg:border-line-strong/70 max-lg:bg-subtle max-lg:text-fg-2 max-lg:light:bg-panel pointer-coarse:size-8 max-lg:pointer-coarse:size-9'
                }
            >
                {children ? (
                    <>
                        {children}
                        <span className="sr-only">, {label}</span>
                    </>
                ) : (
                    <ChevronDown size={13} strokeWidth={2} aria-hidden="true" />
                )}
            </button>
            <PickSurface open={open} title={label} tall places trigger={button} onClose={close}>
                <PickList
                    label={label}
                    placeholder={placeholder}
                    searchable
                    sheet={open === 'sheet'}
                    places
                    find={(query) => find(query).map(({ href, ...item }) => ({ ...item, value: href }))}
                    status={status}
                    onPick={({ value }) => {
                        close();
                        router.visit(value);
                    }}
                    onClose={close}
                />
            </PickSurface>
        </span>
    );
}
