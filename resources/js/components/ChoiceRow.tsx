import type { ReactNode } from 'react';

import { ChoiceBadge } from '@/components/ChoiceBadge';
import { cn } from '@/lib/cn';

/** One of two or three large choices that stand side by side, with a mark, a name and what it means. */
export function ChoiceRow({
    name,
    value,
    on,
    barred,
    impossible = false,
    suggested,
    mark,
    title,
    onChoose,
    children,
}: {
    /** The name of the group. */
    name: string;
    value: string;
    on: boolean;
    /** Nobody can choose it now. */
    barred: boolean;
    /** It cannot work at all, so it has no circle to press. */
    impossible?: boolean;
    suggested: boolean;
    mark: ReactNode;
    title: string;
    onChoose: () => void;
    children: ReactNode;
}) {
    return (
        <label
            className={cn(
                'flex min-h-16 min-w-0 items-center gap-3 rounded-lg border px-3.5 py-2.5 transition-[border-color,background-color] duration-150 max-[359px]:gap-2 max-[359px]:px-2.5',
                'has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-(--color-ring)',
                on ? 'border-accent-fg bg-accent-muted' : 'border-line',
                barred ? 'cursor-not-allowed' : !on && 'cursor-pointer hover:border-line-strong',
            )}
        >
            <input
                type="radio"
                name={name}
                value={value}
                checked={on}
                disabled={barred}
                onChange={onChoose}
                className="sr-only"
            />
            <span
                aria-hidden="true"
                className={cn('shrink-0', on ? 'text-accent-fg' : 'text-fg-muted', barred && 'opacity-60')}
            >
                {mark}
            </span>
            <span className="min-w-0 flex-1">
                <span className={cn('block text-[13px] leading-5 font-medium', on ? 'text-fg' : 'text-fg-2')}>
                    {title}
                </span>
                <span className="block max-w-lg text-[12px] leading-4 text-pretty text-fg-muted">{children}</span>
            </span>
            {suggested && <ChoiceBadge mark="suggested" />}
            {!impossible && (
                <span
                    aria-hidden="true"
                    className={cn(
                        'grid size-4 shrink-0 place-items-center rounded-full border',
                        on ? 'border-accent-fg' : 'border-fg-subtle',
                    )}
                >
                    {on && <i className="size-2 rounded-full bg-accent-fg" />}
                </span>
            )}
        </label>
    );
}
