import { useState } from 'react';

import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput } from '@/components/Field';
import { renameTheme } from '@/hooks/useTheme';
import type { OwnTheme } from '@/lib/theme';
import { nameProblem } from '@/lib/themeFile';

/** Null: closed. */
export function RenameTheme({
    theme,
    names,
    onClose,
}: {
    theme: OwnTheme | null;
    /** Of all own themes. */
    names: string[];
    onClose: () => void;
}) {
    // It keeps what it shows while it slides out.
    const [last, setLast] = useState(theme);
    const [name, setName] = useState('');
    if (theme && theme !== last) {
        setLast(theme);
        setName(theme.name);
    }
    const others = names.filter((one) => one !== last?.name);
    const problem = nameProblem(name, others);
    return (
        <Dialog open={theme !== null} onClose={onClose} title="Rename theme" closeButton>
            <form
                className="flex flex-col gap-4"
                onSubmit={(event) => {
                    event.preventDefault();
                    if (!theme || problem) return;
                    if (name !== theme.name) renameTheme(theme, name);
                    onClose();
                }}
            >
                <Field label="Name" error={problem}>
                    {({ id, describedBy, invalid }) => (
                        <TextInput
                            id={id}
                            data-autofocus
                            value={name}
                            maxLength={40}
                            autoComplete="off"
                            aria-describedby={describedBy}
                            aria-invalid={invalid || undefined}
                            onChange={(event) => setName(event.target.value)}
                        />
                    )}
                </Field>
                <div className="flex justify-end">
                    <Button type="submit" disabled={problem !== undefined}>
                        Rename
                    </Button>
                </div>
            </form>
        </Dialog>
    );
}
