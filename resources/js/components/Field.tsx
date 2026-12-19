import type { ComponentPropsWithRef, ReactNode } from 'react';
import { useId } from 'react';

import { CircleAlert } from 'lucide-react';

import { cn } from '@/lib/cn';

/*
 * Primer-style controls: 32px tall on desktop, 40px and 16px text on phones
 * (iOS zooms into anything smaller). Focus turns the border orange with a
 * matching inner ring; an invalid control has a red border.
 */
export const control =
    'block w-full min-h-10 rounded-md border border-line bg-canvas px-3 py-1.5 text-base text-fg shadow-xs transition-[border-color,box-shadow] duration-100 sm:min-h-8 sm:text-sm focus-visible:border-accent focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-accent focus-visible:ring-inset aria-[invalid=true]:border-danger-emphasis aria-[invalid=true]:focus-visible:ring-danger-emphasis disabled:cursor-not-allowed disabled:bg-subtle disabled:text-fg-muted';

interface FieldProps {
    label: ReactNode;
    hint?: ReactNode;
    error?: string;
    children: (ids: { id: string; describedBy: string | undefined; invalid: boolean }) => ReactNode;
    className?: string;
}

/** A label, its control, a hint and the validation error, wired together for screen readers. */
export function Field({ label, hint, error, children, className }: FieldProps) {
    const id = useId();
    const hintId = hint ? `${id}-hint` : undefined;
    const errorId = error ? `${id}-error` : undefined;
    const describedBy = [hintId, errorId].filter(Boolean).join(' ') || undefined;

    return (
        <div className={cn('flex flex-col gap-1.5', className)}>
            <label htmlFor={id} className="text-sm font-semibold text-fg">
                {label}
            </label>
            {children({ id, describedBy, invalid: Boolean(error) })}
            {hint && (
                <p id={hintId} className="text-xs leading-normal text-fg-muted">
                    {hint}
                </p>
            )}
            {error && <ValidationMessage id={errorId}>{error}</ValidationMessage>}
        </div>
    );
}

type TextInputProps = Omit<ComponentPropsWithRef<'input'>, 'className'> & { className?: string; mono?: boolean };

/** Primer's inline validation: a red icon and the message, 12px. */
export function ValidationMessage({ id, children }: { id?: string; children: ReactNode }) {
    return (
        <p id={id} className="flex items-start gap-1 text-xs leading-normal font-medium text-danger-fg">
            <CircleAlert size={14} strokeWidth={2} aria-hidden="true" className="mt-px shrink-0" />
            <span className="min-w-0 [overflow-wrap:anywhere]">
                <span className="sr-only">Error: </span>
                {children}
            </span>
        </p>
    );
}

export function TextInput({ className, mono = false, ...rest }: TextInputProps) {
    return <input className={cn(control, mono && 'font-mono sm:text-[13px]', className)} {...rest} />;
}

type TextAreaProps = Omit<ComponentPropsWithRef<'textarea'>, 'className'> & { className?: string };

export function TextArea({ className, ...rest }: TextAreaProps) {
    return <textarea className={cn(control, 'min-h-24 font-mono sm:text-[13px]', className)} {...rest} />;
}

type SelectProps = Omit<ComponentPropsWithRef<'select'>, 'className'> & { className?: string };

export function Select({ className, children, ...rest }: SelectProps) {
    return (
        <select className={cn(control, 'appearance-auto pr-8', className)} {...rest}>
            {children}
        </select>
    );
}

interface ChoiceProps<T extends string> {
    legend: ReactNode;
    name: string;
    value: T;
    options: Array<{ value: T; label: ReactNode; description?: ReactNode; disabled?: boolean }>;
    onChange: (value: T) => void;
    error?: string;
}

/** A row of radio cards. */
export function Choice<T extends string>({ legend, name, value, options, onChange, error }: ChoiceProps<T>) {
    const id = useId();
    return (
        <fieldset className="flex flex-col gap-1.5" aria-describedby={error ? `${id}-error` : undefined}>
            <legend className="mb-1.5 text-sm font-semibold text-fg">{legend}</legend>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-[repeat(auto-fit,minmax(150px,1fr))]">
                {options.map((option) => (
                    <label
                        key={option.value}
                        className={cn(
                            'flex min-h-10 cursor-pointer items-start gap-2.5 rounded-md border border-line bg-canvas px-3 py-2.5 transition-colors duration-100 hover:bg-subtle has-checked:border-accent has-checked:bg-accent-muted has-disabled:cursor-not-allowed has-disabled:opacity-55 has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-accent-fg',
                        )}
                    >
                        <input
                            type="radio"
                            name={name}
                            value={option.value}
                            checked={value === option.value}
                            disabled={option.disabled}
                            onChange={() => onChange(option.value)}
                            className="mt-0.5 size-4 shrink-0 accent-accent focus-visible:outline-none"
                        />
                        <span className="flex min-w-0 flex-col gap-0.5">
                            <span className="text-sm font-medium text-fg">{option.label}</span>
                            {option.description && <span className="text-xs text-fg-muted">{option.description}</span>}
                        </span>
                    </label>
                ))}
            </div>
            {error && <ValidationMessage id={`${id}-error`}>{error}</ValidationMessage>}
        </fieldset>
    );
}
