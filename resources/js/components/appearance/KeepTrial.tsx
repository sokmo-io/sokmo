import { useEffect, useRef, useState } from 'react';

import { Button } from '@/components/Button';
import { Field, TextInput } from '@/components/Field';
import { endTrial, keepTrial, nameTrial, trialName } from '@/hooks/useTheme';
import { canMove } from '@/lib/motion';
import type { Theme } from '@/lib/theme';
import { MOST_THEMES, nameProblem } from '@/lib/themeFile';

/** Under the tiles for as long as a theme from "Surprise me" shows that nobody kept. Null: there is none. */
export function KeepTrial({ theme, names }: { theme: Theme | null; names: string[] }) {
    // Each press brings a name of its own. It stays what somebody typed for as long as the same theme shows.
    const [last, setLast] = useState<Theme | null>(null);
    const [name, setName] = useState('');
    if (theme !== last) {
        setLast(theme);
        setName(trialName());
    }
    // On a phone the button can be at the lower edge, with this under it. Nothing moves when it can be seen already.
    const form = useRef<HTMLFormElement>(null);
    const shown = theme?.name;
    useEffect(() => {
        if (shown) form.current?.scrollIntoView?.({ block: 'nearest', behavior: canMove() ? 'smooth' : 'auto' });
    }, [shown]);
    // It goes away with the button that was pressed, so the keyboard goes on at what came of it.
    const [next, setNext] = useState<string | null>(null);
    useEffect(() => {
        if (theme || !next) return;
        document.querySelector<HTMLElement>(next)?.focus();
        setNext(null);
    }, [theme, next]);
    // More than the account takes, when another device was quicker.
    const over = names.length - MOST_THEMES + 1;
    const full = over > 0;
    const problem = nameProblem(name, names);
    return (
        <>
            <p role="status" className="sr-only">
                {theme && `${theme.name}, a ${theme.base} theme. It is not kept yet.`}
            </p>
            {theme && (
                <form
                    ref={form}
                    aria-label="Keep this theme"
                    className="mx-4 mt-2.5 flex flex-col gap-2 rounded-lg border border-line bg-subtle p-3"
                    onSubmit={(event) => {
                        event.preventDefault();
                        if (full || problem) return;
                        setNext(`[data-key="${keepTrial(name)}"] button`);
                    }}
                >
                    <Field label="Name" error={full ? undefined : problem}>
                        {({ id, describedBy, invalid }) => (
                            <div className="flex flex-wrap gap-2">
                                <TextInput
                                    id={id}
                                    value={name}
                                    maxLength={40}
                                    autoComplete="off"
                                    aria-describedby={describedBy}
                                    aria-invalid={invalid || undefined}
                                    onChange={(event) => {
                                        setName(event.target.value);
                                        nameTrial(event.target.value);
                                    }}
                                    className="min-w-32 flex-1"
                                />
                                <div className="flex gap-2 max-[359px]:w-full max-[359px]:*:flex-1">
                                    <Button
                                        type="submit"
                                        className="beside-field"
                                        disabled={full || problem !== undefined}
                                    >
                                        Keep
                                    </Button>
                                    <Button
                                        type="button"
                                        variant="default"
                                        className="beside-field"
                                        onClick={() => {
                                            setNext('#surprise');
                                            endTrial();
                                        }}
                                    >
                                        Undo
                                    </Button>
                                </div>
                            </div>
                        )}
                    </Field>
                    <p className={full ? 'text-[12.5px] text-attention-fg' : 'text-[12.5px] text-fg-muted'}>
                        {full
                            ? `You have ${names.length} themes. Remove ${over === 1 ? 'one' : over} to keep this one.`
                            : 'Only shown in this tab until you keep it.'}
                    </p>
                </form>
            )}
        </>
    );
}
