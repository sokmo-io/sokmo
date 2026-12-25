import { useEffect, useRef, useState, type ComponentPropsWithRef } from 'react';

import { cn } from '@/lib/cn';

import { TextInput } from './Field';
import { Eye, EyeOff } from './icons';

type PasswordInputProps = Omit<ComponentPropsWithRef<typeof TextInput>, 'type' | 'mono'> & {
    /** What the button calls it, where two of them stand in one form. */
    what?: string;
};

/** A hidden password with a button that shows it. Sending the form hides it again. */
export function PasswordInput({ what = 'password', className, id, ...rest }: PasswordInputProps) {
    const [shown, setShown] = useState(false);
    const around = useRef<HTMLDivElement>(null);
    const Icon = shown ? EyeOff : Eye;

    useEffect(() => {
        const form = around.current?.closest('form');
        const hide = () => setShown(false);
        form?.addEventListener('submit', hide);
        return () => form?.removeEventListener('submit', hide);
    }, []);

    return (
        <div ref={around} className="relative">
            <TextInput
                id={id}
                data-password
                {...rest}
                type={shown ? 'text' : 'password'}
                // A visible password is a text field: phones would write its first letter large.
                autoCapitalize="none"
                autoCorrect="off"
                spellCheck={false}
                className={cn('pr-10 pointer-coarse:pr-12', className)}
            />
            <button
                type="button"
                aria-controls={id}
                aria-label={`${shown ? 'Hide' : 'Show'} ${what}`}
                // With a mouse the cursor stays in the field.
                onMouseDown={(event) => event.preventDefault()}
                onClick={() => setShown(!shown)}
                className="absolute inset-y-0 right-0 grid w-9 cursor-pointer place-items-center rounded-md text-fg-muted transition-colors duration-[120ms] hover:text-fg pointer-coarse:w-11"
            >
                <Icon size={16} />
            </button>
        </div>
    );
}
