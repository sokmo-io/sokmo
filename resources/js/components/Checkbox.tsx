import type { InputHTMLAttributes, ReactNode } from 'react';
import { useEffect, useId, useRef } from 'react';
import { cn } from '@/lib/cn';

type Tone = 'accent' | 'danger';

type CheckboxProps = Omit<InputHTMLAttributes<HTMLInputElement>, 'type' | 'onChange' | 'checked'> & {
    checked: boolean;
    onCheckedChange: (checked: boolean) => void;
    /** Some of what it stands for is chosen, but not all. */
    indeterminate?: boolean;
    /** `danger` for a choice that makes an action destroy more, such as deleting a database too. */
    tone?: Tone;
};

const fills: Record<Tone, string> = {
    accent: 'checked:border-accent-fg checked:bg-accent-fg indeterminate:border-accent-fg indeterminate:bg-accent-fg',
    danger: 'checked:border-destructive checked:bg-destructive indeterminate:border-destructive indeterminate:bg-destructive',
};
const marks: Record<Tone, string> = {
    accent: 'text-canvas',
    danger: 'text-white',
};

/**
 * A native checkbox with Sokmo's look. The input stays real, so labels, forms, keyboard and
 * screen readers work unchanged; only its box is drawn. The tick draws itself in 160ms, and a
 * press shrinks the box slightly so it feels pressed.
 */
export function Checkbox({
    checked,
    onCheckedChange,
    indeterminate = false,
    tone = 'accent',
    className,
    ...props
}: CheckboxProps) {
    const input = useRef<HTMLInputElement>(null);
    // HTML has no attribute for it. A press clears it, so it is set again after every change.
    useEffect(() => {
        if (input.current) input.current.indeterminate = indeterminate;
    }, [indeterminate, checked]);
    return (
        <span className={cn('relative inline-grid size-4 shrink-0 place-items-center', className)}>
            <input
                {...props}
                ref={input}
                type="checkbox"
                checked={checked}
                onChange={(event) => onCheckedChange(event.target.checked)}
                className={cn(
                    'peer col-start-1 row-start-1 size-4 cursor-pointer appearance-none rounded-[min(var(--radius-knob),5px)] border border-control-line bg-control',
                    'transition-[background-color,border-color,transform] duration-150 ease-[cubic-bezier(0.23,1,0.32,1)]',
                    'hover:border-fg-subtle active:scale-[0.9] motion-reduce:transition-none motion-reduce:active:scale-100',
                    'focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-(--color-ring)',
                    'disabled:cursor-not-allowed disabled:opacity-50 aria-invalid:border-danger-line',
                    fills[tone],
                )}
            />
            <svg
                aria-hidden="true"
                viewBox="0 0 12 12"
                className={cn(
                    'pointer-events-none col-start-1 row-start-1 size-3 opacity-0 peer-checked:opacity-100 peer-disabled:peer-checked:opacity-60',
                    '[stroke-dasharray:12] [stroke-dashoffset:12] peer-checked:[stroke-dashoffset:0]',
                    'transition-[stroke-dashoffset,opacity] duration-[160ms] ease-[cubic-bezier(0.23,1,0.32,1)] motion-reduce:transition-none',
                    marks[tone],
                )}
                fill="none"
                stroke="currentColor"
                strokeWidth="1.9"
                strokeLinecap="round"
                strokeLinejoin="round"
            >
                <path d="M2.6 6.3 4.9 8.5 9.4 3.6" />
            </svg>
            <span
                aria-hidden="true"
                className={cn(
                    'pointer-events-none col-start-1 row-start-1 h-0.5 w-2 rounded-full bg-current opacity-0 peer-indeterminate:opacity-100',
                    marks[tone],
                )}
            />
        </span>
    );
}

type CheckboxCardProps = Omit<CheckboxProps, 'id'> & {
    label: ReactNode;
    description?: ReactNode;
};

/** A checkbox with a label and an optional description; the whole row is the hit area. */
export function CheckboxCard({ label, description, tone = 'accent', className, ...props }: CheckboxCardProps) {
    const id = useId();
    const describedBy = description ? id + '-description' : undefined;
    return (
        <label
            htmlFor={id}
            className={cn(
                'flex min-h-10 cursor-pointer items-start gap-2.5 rounded-md border border-line-muted bg-sunken px-3 py-2.5',
                'transition-colors duration-[120ms] hover:border-line has-disabled:cursor-not-allowed',
                tone === 'danger'
                    ? 'has-checked:border-danger-line has-checked:bg-danger-muted'
                    : 'has-checked:border-accent-line has-checked:bg-accent-muted',
                className,
            )}
        >
            <Checkbox {...props} id={id} tone={tone} aria-describedby={describedBy} className="mt-0.5" />
            <span className="flex min-w-0 flex-col gap-0.5">
                <span className="font-medium text-fg">{label}</span>
                {description && (
                    <span id={describedBy} className="text-fg-muted">
                        {description}
                    </span>
                )}
            </span>
        </label>
    );
}
