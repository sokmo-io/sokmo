import { useEffect, useState, type ReactNode } from 'react';

import { Field, TextInput } from '@/components/Field';
import { isHex } from '@/lib/theme';

/** A colour to pick or to type. The panel gets it as soon as it is one; until then it keeps the last. */
export function ColourField({
    label,
    value,
    note,
    onChange,
}: {
    label: string;
    value: string;
    /** What became of it, such as a colour that had to move. */
    note?: ReactNode;
    onChange: (colour: string) => void;
}) {
    const [typed, setTyped] = useState(value);
    useEffect(() => setTyped(value), [value]);
    const wrong = !isHex(typed);
    return (
        <Field label={label} error={wrong ? 'Write it like #1a2b3c.' : undefined} hint={!wrong && note}>
            {({ id, describedBy, invalid }) => (
                <div className="flex items-center gap-2">
                    <input
                        type="color"
                        aria-label={`Pick: ${label}`}
                        value={value}
                        onChange={(event) => onChange(event.target.value)}
                        className="h-8 w-11 shrink-0 cursor-pointer rounded-md border border-control-line bg-control p-1 pointer-coarse:h-11"
                    />
                    <TextInput
                        id={id}
                        mono
                        aria-describedby={describedBy}
                        aria-invalid={invalid || undefined}
                        value={typed}
                        onChange={(event) => {
                            const next = event.target.value.trim().toLowerCase();
                            setTyped(next);
                            if (isHex(next)) onChange(next);
                        }}
                        maxLength={7}
                        autoComplete="off"
                        spellCheck={false}
                    />
                </div>
            )}
        </Field>
    );
}

/** The same in a heading, where there is no room for a label. Its problem goes to whoever has the room. */
export function ColourInHeading({
    label,
    value,
    describedBy,
    onChange,
    onWrong,
}: {
    label: string;
    value: string;
    describedBy?: string;
    onChange: (colour: string) => void;
    onWrong: (wrong: boolean) => void;
}) {
    const [typed, setTyped] = useState(value);
    // Another colour from elsewhere, such as Undo, takes the place of what was typed, and of what was wrong with it.
    useEffect(() => {
        setTyped(value);
        onWrong(false);
    }, [value, onWrong]);
    return (
        <span className="-my-1.5 flex items-center gap-1.5">
            <input
                type="color"
                aria-label={`Pick: ${label}`}
                value={value}
                onChange={(event) => (onWrong(false), onChange(event.target.value))}
                className="h-8 w-9 shrink-0 cursor-pointer rounded-md border border-control-line bg-control p-1 pointer-coarse:h-9"
            />
            <input
                aria-label={label}
                aria-describedby={describedBy}
                aria-invalid={!isHex(typed) || undefined}
                value={typed}
                maxLength={7}
                autoComplete="off"
                spellCheck={false}
                onChange={(event) => {
                    const next = event.target.value.trim().toLowerCase();
                    setTyped(next);
                    onWrong(!isHex(next));
                    if (isHex(next)) onChange(next);
                }}
                className="h-8 w-[84px] rounded-md border border-control-line bg-control px-2 font-mono text-[12px] text-fg aria-invalid:border-danger-fg pointer-coarse:h-9 max-sm:text-[16px] max-sm:w-[100px]"
            />
        </span>
    );
}

/** The colour that stands there in the end, beside a few words. */
export function Became({ colour, children }: { colour: string; children: ReactNode }) {
    return (
        <span className="flex items-start gap-1.5">
            <i
                aria-hidden="true"
                className="mt-[3px] size-2.5 shrink-0 rounded-[3px] border border-line-strong"
                style={{ background: colour }}
            />
            <span>{children}</span>
        </span>
    );
}
