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
