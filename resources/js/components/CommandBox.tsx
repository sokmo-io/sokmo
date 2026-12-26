import { Fragment, useMemo, type ReactNode } from 'react';

import { cn } from '@/lib/cn';
import { commandPieces, type CommandPart } from '@/lib/commandTokens';

import { CopyButton } from './Actions';

const tones: Record<CommandPart, string | undefined> = {
    program: 'text-accent-fg font-medium',
    option: 'text-code-option',
    address: 'text-info-fg',
    secret: 'text-code-muted',
    text: 'text-success-fg',
    pipe: 'text-code-muted',
    root: 'text-code-root font-semibold',
    plain: undefined,
};

/** Lets a long path break after a slash. A `<wbr>` is nothing in a copy. */
export const breaks = (text: string) =>
    text.split(/(?<=[^/:]\/)(?=[^/])/).map((part, index) => (
        <Fragment key={index}>
            {index > 0 && <wbr />}
            {part}
        </Fragment>
    ));

/** A command in colours. What a person selects and copies is the command itself. */
export function CommandText({ value }: { value: string }) {
    const pieces = useMemo(() => commandPieces(value), [value]);
    return pieces.map(({ tokens, whole }, index) => {
        const text = tokens.map(({ text, part }, at) => (
            <span key={at} className={tones[part]}>
                {whole || part === 'secret' ? text : breaks(text)}
            </span>
        ));
        const address = !whole && tokens.some(({ part }) => part === 'address');
        return (
            <span
                key={index}
                // An address goes to the next line as a whole when it fits there.
                className={cn(whole && 'whitespace-nowrap', address && 'inline-block max-w-full align-top')}
            >
                {text}
            </span>
        );
    });
}

/** A command as a small terminal: a header with what it is and a Copy button, the command below. */
export function CommandBox({
    value,
    label,
    primary = false,
    choice,
}: {
    value: string;
    label: string;
    /** The one command of the page: larger, with the solid button. */
    primary?: boolean;
    /** Stands in the header instead of the word "bash". */
    choice?: ReactNode;
}) {
    return (
        <div className="overflow-hidden rounded-md border border-line bg-code">
            <div
                className={cn(
                    'flex items-center justify-between gap-2 border-b border-line py-1.5',
                    primary ? 'px-1.5' : 'px-3',
                )}
            >
                {choice ?? (
                    <span className="font-mono text-[11px] text-fg-subtle">
                        {/^ssh-(ed25519|rsa) /.test(value) ? 'key' : 'bash'}
                    </span>
                )}
                <CopyButton
                    value={value}
                    label={label}
                    size={primary ? 'md' : 'sm'}
                    variant={primary ? 'primary' : 'default'}
                    className={primary ? undefined : 'tap-compact pointer-coarse:h-8!'}
                />
            </div>
            <code
                className={cn(
                    'block font-mono text-code-fg select-all [overflow-wrap:anywhere]',
                    primary ? 'px-4 py-3.5 text-[12.5px] leading-[21px]' : 'px-3 py-2.5 text-[11.5px] leading-relaxed',
                )}
            >
                <CommandText value={value} />
            </code>
        </div>
    );
}
