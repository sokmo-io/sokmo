import type { ComponentPropsWithRef, ReactNode } from 'react';
import { useId } from 'react';

import { cn } from '@/lib/cn';

import { StatusMark } from './StatusLed';

/*
 * Controls (direction E): 32px tall on a pointer, 40px on touch (with 16px
 * text on phones, where iOS zooms into anything smaller). A control fill a
 * step off the panel and a strong hairline so it reads in both themes; focus
 * draws the green ring; an invalid control has a red border.
 */
export const control =
    'block w-full min-h-8 rounded-md border border-control-line bg-control px-2.5 py-[5px] text-base text-fg transition-[border-color] duration-[120ms] hover:border-fg-subtle sm:text-[12.5px] sm:leading-5 pointer-coarse:min-h-10 focus-visible:border-accent-line focus-visible:outline-none focus-visible:ring-[3px] focus-visible:ring-(--color-accent-muted) focus-visible:shadow-[0_0_0_1px_var(--color-ring)] aria-[invalid=true]:border-danger-line aria-[invalid=true]:focus-visible:ring-danger-muted aria-[invalid=true]:focus-visible:shadow-[0_0_0_1px_var(--color-danger-fg)] disabled:cursor-not-allowed disabled:border-line disabled:bg-subtle disabled:text-fg-muted';

interface FieldProps {
    label: ReactNode;
    /** A small button at the right of the label. */
    action?: ReactNode;
    hint?: ReactNode;
    error?: string;
    children: (ids: { id: string; describedBy: string | undefined; invalid: boolean }) => ReactNode;
    className?: string;
}

/** A label, its control, a hint and the validation error, wired together for screen readers. */
export function Field({ label, action, hint, error, children, className }: FieldProps) {
    const id = useId();
    const hintId = hint ? `${id}-hint` : undefined;
    const errorId = error ? `${id}-error` : undefined;
    const describedBy = [hintId, errorId].filter(Boolean).join(' ') || undefined;
    const name = (
        <label htmlFor={id} className="text-[12.5px] font-medium text-fg">
            {label}
        </label>
    );

    return (
        <div className={cn('flex flex-col gap-1.5', className)}>
            {action ? (
                <div className="flex min-h-4 items-center justify-between gap-3">
                    {name}
                    {action}
                </div>
            ) : (
                name
            )}
            {children({ id, describedBy, invalid: Boolean(error) })}
            {hint && (
                <p id={hintId} className="text-[11.5px] leading-normal text-fg-muted">
                    {hint}
                </p>
            )}
            {error && <ValidationMessage id={errorId}>{error}</ValidationMessage>}
        </div>
    );
}

type TextInputProps = Omit<ComponentPropsWithRef<'input'>, 'className'> & {
    className?: string;
    mono?: boolean;
};

/** Inline validation: the cross and the message, 13px. */
export function ValidationMessage({ id, children }: { id?: string; children: ReactNode }) {
    return (
        <p id={id} className="flex items-start gap-1.5 text-[12px] leading-normal font-medium text-danger-fg">
            <StatusMark tone="bad" className="mt-[3px]" />
            <span className="min-w-0 [overflow-wrap:anywhere]">
                <span className="sr-only">Error: </span>
                {children}
            </span>
        </p>
    );
}

export function TextInput({ className, mono = false, ...rest }: TextInputProps) {
    return <input className={cn(control, mono && 'font-mono sm:text-[12px]', className)} {...rest} />;
}

type TextAreaProps = Omit<ComponentPropsWithRef<'textarea'>, 'className'> & {
    className?: string;
};

export function TextArea({ className, ...rest }: TextAreaProps) {
    return <textarea className={cn(control, 'min-h-24 py-2 font-mono sm:text-[12px]', className)} {...rest} />;
}

interface ChoiceProps<T extends string> {
    legend: ReactNode;
    name: string;
    /** Null: nothing is chosen yet. */
    value: T | null;
    options: Array<{
        value: T;
        label: ReactNode;
        description?: ReactNode;
        disabled?: boolean;
    }>;
    onChange: (value: T) => void;
    error?: string;
    /** Short options, three in a row of a dialog. */
    narrow?: boolean;
    /** Below each other: for a dialog of 440 px, where two in a row leave the third alone. */
    column?: boolean;
    /** The dialog opens with the chosen option focused. */
    autoFocus?: boolean;
}

/** A row of radio cards. */
export function Choice<T extends string>({
    legend,
    name,
    value,
    options,
    onChange,
    error,
    narrow = false,
    column = false,
    autoFocus = false,
}: ChoiceProps<T>) {
    const id = useId();
    return (
        <fieldset
            role="radiogroup"
            className="flex flex-col gap-1.5"
            aria-invalid={error ? true : undefined}
            aria-describedby={error ? `${id}-error` : undefined}
        >
            <legend className="mb-1.5 text-[12.5px] font-medium text-fg">{legend}</legend>
            <div
                className={cn(
                    'grid grid-cols-1 gap-2',
                    !column &&
                        (narrow
                            ? 'sm:grid-cols-2 sm:[&>:last-child:nth-child(odd)]:col-span-2'
                            : 'sm:grid-cols-[repeat(auto-fit,minmax(190px,1fr))]'),
                )}
            >
                {options.map((option) => (
                    <label
                        key={option.value}
                        className={cn(
                            'flex min-h-10 cursor-pointer items-start gap-2.5 rounded-md border border-line px-2.5 py-2 transition-colors duration-[120ms] hover:border-line-strong has-checked:border-accent-line has-checked:bg-accent-muted has-disabled:cursor-not-allowed has-disabled:opacity-55 has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-(--color-ring)',
                        )}
                    >
                        <input
                            type="radio"
                            name={name}
                            value={option.value}
                            checked={value === option.value}
                            disabled={option.disabled}
                            data-autofocus={(autoFocus && value === option.value) || undefined}
                            onChange={() => onChange(option.value)}
                            className="mt-0.5 size-4 shrink-0 accent-accent-fg focus-visible:outline-none"
                        />
                        <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                            <span className="text-[12.5px] font-medium text-fg">{option.label}</span>
                            {option.description && (
                                <span className="text-[12px] leading-snug text-fg-muted">{option.description}</span>
                            )}
                        </span>
                    </label>
                ))}
            </div>
            {error && <ValidationMessage id={`${id}-error`}>{error}</ValidationMessage>}
        </fieldset>
    );
}
