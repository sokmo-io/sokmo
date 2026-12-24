import { useContext, useRef, useState, type ReactNode, type Ref } from 'react';

import { ChevronDown, ChevronRight } from '@/components/icons';
import { cn } from '@/lib/cn';
import { searchRows } from '@/lib/siteSearch';

import { ChoiceBadge } from './ChoiceBadge';
import { control } from './Field';
import { filterRow, InFilterSheet } from './FilterTiles';
import { PickList, type PickItem } from './PickList';
import { FEW, openPicker, PickSurface, type PickOpen } from './PickSurface';

export type PickOption = Omit<PickItem, 'current'>;

/** The choices for rows that have an id and a name. */
export const named = (rows: Array<{ id: string; name: string }>): PickOption[] =>
    rows.map(({ id, name }) => ({ value: id, label: name }));

interface PickerProps {
    /** What is chosen, such as "Project". It names the control and is the title of the phone's sheet. */
    label: string;
    value: string | null | undefined;
    options: PickOption[];
    onChange: (value: string) => void;
    /** Shown while nothing is chosen. */
    placeholder?: string;
    searchPlaceholder?: string;
    /** Says what is chosen while the options are not there yet. */
    text?: string;
    /** Has a search although the options are few, or not there yet. */
    searchable?: boolean;
    /** In place of the options while they load, or when they did not. */
    status?: ReactNode;
    /** A quiet line under the last option, such as what is not in the list. */
    note?: ReactNode;
    /** The pointer or the focus reached the button, or it opens: a good time to load the options. */
    onNear?: () => void;
    /** `field` stands in a form, as tall as an input. `bar` stands beside buttons, as tall as they are. */
    size?: 'field' | 'bar';
    id?: string;
    name?: string;
    disabled?: boolean;
    invalid?: boolean;
    describedBy?: string;
    autoFocus?: boolean;
    className?: string;
    ref?: Ref<HTMLButtonElement>;
    'data-project-filter'?: string;
}

/**
 * Chooses one of a list, everywhere in the panel. On a phone the list is a sheet that rises from the
 * bottom; on a wider screen it is a menu under the button. A long list has a search.
 */
export function Picker({
    label,
    value,
    options,
    onChange,
    placeholder = 'Choose…',
    searchPlaceholder = 'Search',
    text,
    searchable = options.length > FEW,
    status,
    note,
    onNear,
    size = 'field',
    id,
    name,
    disabled = false,
    invalid = false,
    describedBy,
    autoFocus = false,
    className,
    ref,
    ...rest
}: PickerProps) {
    const [open, setOpen] = useState<PickOpen>(null);
    const button = useRef<HTMLButtonElement | null>(null);
    /** A line in the sheet of the filters, where nothing else says what it chooses. */
    const line = useContext(InFilterSheet);
    const chosen = options.find((option) => option.value === value);
    const shown = text ?? chosen?.label;

    function close() {
        setOpen(null);
        // The sheet gives focus back by itself.
        if (open === 'menu') button.current?.focus();
    }

    return (
        <>
            <button
                ref={(node) => {
                    button.current = node;
                    if (typeof ref === 'function') ref(node);
                    else if (ref) ref.current = node;
                }}
                type="button"
                id={id}
                role="combobox"
                aria-label={id ? undefined : label}
                aria-haspopup="listbox"
                aria-expanded={open !== null}
                aria-invalid={invalid}
                aria-describedby={describedBy}
                data-autofocus={autoFocus ? '' : undefined}
                disabled={disabled}
                title={shown}
                onPointerEnter={onNear}
                onFocus={onNear}
                onClick={() => {
                    onNear?.();
                    setOpen(open ? null : openPicker());
                }}
                onKeyDown={(event) => {
                    if (!open && (event.key === 'ArrowDown' || event.key === 'ArrowUp')) {
                        event.preventDefault();
                        setOpen(openPicker());
                    }
                }}
                className={
                    line
                        ? filterRow
                        : cn(
                              'items-center gap-2 text-left',
                              size === 'field'
                                  ? cn(control, 'flex')
                                  : 'ui-press inline-flex h-8 max-w-full min-w-0 rounded-md border border-line-strong/70 bg-subtle pr-2.5 pl-3 text-[12.5px] font-medium text-fg hover:border-line-strong hover:bg-raised disabled:opacity-60 light:bg-panel light:hover:bg-subtle pointer-coarse:h-9',
                              className,
                          )
                }
                {...rest}
            >
                {line && <span className="mr-auto shrink-0 text-fg-muted">{label}</span>}
                {chosen?.icon && (
                    <span aria-hidden="true" className="shrink-0">
                        {chosen.icon}
                    </span>
                )}
                <span
                    className={cn(
                        'truncate',
                        size === 'field' ? 'w-0 flex-1' : line ? 'min-w-0' : 'min-w-0 flex-1',
                        // The padding leaves room below the letters, which truncate would cut off.
                        size === 'bar' && '-my-1 trim-text py-1',
                        shown === undefined && size === 'field' && 'text-fg-muted',
                    )}
                >
                    {shown ?? placeholder}
                    {size === 'field' && chosen?.hint && <span className="text-fg-muted"> · {chosen.hint}</span>}
                </span>
                {size === 'field' && chosen?.badge && <ChoiceBadge mark={chosen.badge} />}
                {line ? (
                    <ChevronRight size={16} aria-hidden="true" className="-mr-1 shrink-0 text-fg-subtle" />
                ) : (
                    <ChevronDown size={14} strokeWidth={2} aria-hidden="true" className="shrink-0 text-fg-2" />
                )}
            </button>
            {name && <input type="hidden" name={name} value={value ?? ''} />}
            <PickSurface open={open} title={label} tall={searchable} trigger={button} onClose={close}>
                <PickList
                    label={label}
                    placeholder={searchPlaceholder}
                    searchable={searchable}
                    sheet={open === 'sheet'}
                    status={status}
                    note={note}
                    find={(query) =>
                        searchRows(options, query, (option) => [
                            option.label,
                            `${option.hint ?? ''} ${option.group ?? ''} ${option.words ?? ''}`,
                        ]).map((option) => ({ ...option, current: option.value === value }))
                    }
                    onPick={(item) => {
                        close();
                        if (item.value !== value) onChange(item.value);
                    }}
                    onClose={close}
                />
            </PickSurface>
        </>
    );
}
