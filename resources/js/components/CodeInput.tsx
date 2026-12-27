import type { RefObject } from 'react';

import { cn } from '@/lib/cn';

export const EMPTY_CODE = ['', '', '', '', '', ''];

interface CodeInputProps {
    /** Goes on the first digit, so a label can point to it. */
    id?: string;
    digits: string[];
    onDigits: (digits: string[]) => void;
    /** The sixth digit or a pasted code sends it: no extra click. */
    onComplete: (code: string) => void;
    /** The parent moves the focus after a refused code. */
    inputs: RefObject<Array<HTMLInputElement | null>>;
    invalid?: boolean;
    describedBy?: string;
    readOnly?: boolean;
    /** Which code it is, for screen readers. */
    label?: string;
    /** Off where something above it comes first: a phone would open its keyboard over it. */
    takesFocus?: boolean;
}

/** Six boxes for the code from an authenticator app or an email. */
export function CodeInput({
    id,
    digits,
    onDigits,
    onComplete,
    inputs,
    invalid = false,
    describedBy,
    readOnly = false,
    label = 'Authenticator code',
    takesFocus = true,
}: CodeInputProps) {
    function enter(index: number, value: string) {
        if (readOnly) return;
        const text = value.replace(/\s/g, '');
        if (/^\d{6}$/.test(text)) {
            onDigits(text.split(''));
            inputs.current[5]?.focus();
            onComplete(text);
        } else if (/^\d?$/.test(text)) {
            const next = digits.map((digit, i) => (i === index ? text : digit));
            onDigits(next);
            if (text) inputs.current[index + 1]?.focus();
            if (text && next.every(Boolean)) onComplete(next.join(''));
        }
    }

    return (
        <div
            role="group"
            aria-label={label}
            data-tall
            className={cn('flex items-center gap-1.5 sm:gap-2', invalid && 'otp-error')}
        >
            {digits.map((digit, index) => (
                <input
                    key={index}
                    id={index === 0 ? id : undefined}
                    ref={(el) => {
                        inputs.current[index] = el;
                    }}
                    aria-label={`Digit ${index + 1} of 6`}
                    aria-describedby={describedBy}
                    aria-invalid={invalid}
                    className={cn(
                        'h-12 min-w-0 flex-1 rounded-md border border-control-line bg-control text-center font-mono text-xl text-fg focus:outline-2 focus:outline-offset-1 focus:outline-ring aria-invalid:border-danger-line',
                        index === 3 && 'ml-2',
                    )}
                    inputMode="numeric"
                    autoComplete={index === 0 ? 'one-time-code' : 'off'}
                    autoFocus={takesFocus && index === 0}
                    data-autofocus={(takesFocus && index === 0) || undefined}
                    value={digit}
                    readOnly={readOnly}
                    onFocus={(event) => event.currentTarget.select()}
                    onChange={(event) => enter(index, event.target.value)}
                    onPaste={(event) => {
                        event.preventDefault();
                        enter(index, event.clipboardData.getData('text'));
                    }}
                    onKeyDown={(event) => {
                        if (event.key === 'Backspace') {
                            event.preventDefault();
                            const previous = digit ? index : Math.max(0, index - 1);
                            enter(previous, '');
                            inputs.current[previous]?.focus();
                        } else if (event.key === 'ArrowRight' || event.key === 'ArrowLeft') {
                            event.preventDefault();
                            inputs.current[index + (event.key === 'ArrowLeft' ? -1 : 1)]?.focus();
                        }
                    }}
                />
            ))}
        </div>
    );
}
