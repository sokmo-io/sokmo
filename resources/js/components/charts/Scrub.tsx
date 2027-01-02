import { useState, type KeyboardEvent } from 'react';

import { chosen } from '@/components/Segmented';
import { useRovingFocus } from '@/hooks/useRovingFocus';
import { cn } from '@/lib/cn';

export function scrubIndex(key: string, current: number, length: number) {
    switch (key) {
        case 'Home':
            return 0;
        case 'End':
            return length - 1;
        case 'ArrowLeft':
        case 'ArrowDown':
            return Math.max(0, current - 1);
        case 'ArrowRight':
        case 'ArrowUp':
            return Math.min(length - 1, current + 1);
        case 'Escape':
            return null;
        default:
            return undefined;
    }
}

export function useScrub(length: number, label: string, describe: (index: number) => string) {
    const [index, setHover] = useState<number | null>(null);
    const last = length - 1;
    const hover = index === null || !length ? null : Math.min(index, last);
    const current = hover ?? last;
    const controls = {
        role: 'slider',
        'aria-label': label,
        'aria-valuemin': length ? 1 : 0,
        'aria-valuemax': length,
        'aria-valuenow': current + 1,
        'aria-valuetext': length ? describe(current) : 'No readings',
        tabIndex: length ? 0 : -1,
        onKeyDown(event: KeyboardEvent) {
            const next = scrubIndex(event.key, current, length);
            if (next !== undefined) {
                event.preventDefault();
                setHover(next);
            }
        },
        onFocus: () => setHover((index) => index ?? last),
        onBlur: () => setHover(null),
        onPointerLeave: () => setHover(null),
    };
    return { hover, setHover, controls };
}

export function RangeControl<T extends string>({
    options,
    value,
    onChange,
    label,
}: {
    options: readonly T[];
    value: T;
    onChange: (next: T) => void;
    label: string;
}) {
    const { row, item } = useRovingFocus(value);
    return (
        <span
            {...row}
            role="toolbar"
            aria-label={label}
            className="nums inline-flex rounded-md border border-line bg-sunken p-0.5 text-xs"
        >
            {options.map((option) => (
                <button
                    type="button"
                    key={option}
                    {...item(option)}
                    aria-pressed={option === value}
                    onClick={() => onChange(option)}
                    className={cn(
                        'trim-text h-6 rounded px-2 font-medium max-lg:min-w-11! pointer-coarse:h-8 pointer-coarse:min-w-11!',
                        option === value ? chosen : 'text-fg-muted hover:text-fg',
                    )}
                >
                    {option}
                </button>
            ))}
        </span>
    );
}
