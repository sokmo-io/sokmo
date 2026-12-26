import type { InputHTMLAttributes } from 'react';

import { cn } from '@/lib/cn';

type SwitchProps = Omit<InputHTMLAttributes<HTMLInputElement>, 'type' | 'role' | 'onChange' | 'checked'> & {
    checked: boolean;
    onCheckedChange: (checked: boolean) => void;
};

/** On or off. A native checkbox below, so labels, the keyboard and screen readers work by themselves. */
export function Switch({ checked, onCheckedChange, className, ...props }: SwitchProps) {
    return (
        <span className={cn('relative inline-block h-5 w-9 shrink-0', className)}>
            <input
                {...props}
                type="checkbox"
                role="switch"
                checked={checked}
                onChange={(event) => onCheckedChange(event.target.checked)}
                className={cn(
                    'peer absolute inset-0 m-0 size-full cursor-pointer appearance-none rounded-full border border-control-line bg-control',
                    'transition-[background-color,border-color] duration-150 ease-[cubic-bezier(0.23,1,0.32,1)] hover:border-fg-subtle',
                    'checked:border-accent-fg checked:bg-accent-fg checked:hover:border-accent-fg',
                    'focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-(--color-ring)',
                    'disabled:cursor-not-allowed disabled:opacity-50',
                )}
            />
            <i
                aria-hidden="true"
                className="ui-switch pointer-events-none absolute top-[3px] left-[3px] size-3.5 rounded-full bg-fg-2 peer-checked:translate-x-4 peer-checked:bg-canvas peer-disabled:opacity-60"
            />
        </span>
    );
}
