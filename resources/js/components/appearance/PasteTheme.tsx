import { useId, useState } from 'react';

import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { Field, TextArea } from '@/components/Field';
import { parseTheme, type Problem, type Theme } from '@/lib/theme';

import { ThemePicture } from './ThemePicture';

const EXAMPLE = `name = "Harbour"

[colors]
background = "#0f1720"
card = "#17222e"
accent = "#f0a04b"

[cards]
style = "raised"`;

/** Reads a theme that somebody sent, shows it first, and names each line that it cannot use. */
export function PasteTheme({
    open,
    onClose,
    onUse,
}: {
    open: boolean;
    onClose: () => void;
    onUse: (theme: Theme) => void;
}) {
    const said = useId();
    const [text, setText] = useState('');
    const { theme, problems, skipped } = parseTheme(text);
    const close = () => {
        setText('');
        onClose();
    };
    return (
        <Dialog
            open={open}
            onClose={close}
            title="Paste a theme"
            description="It takes the place of your own theme."
            className="sm:w-[min(520px,calc(100vw-2rem))]!"
        >
            <Field label="Theme">
                {({ id }) => (
                    <TextArea
                        id={id}
                        data-autofocus
                        rows={10}
                        value={text}
                        placeholder={EXAMPLE}
                        spellCheck={false}
                        aria-describedby={said}
                        aria-invalid={(text.trim() !== '' && problems.length > 0) || undefined}
                        onChange={(event) => setText(event.target.value)}
                    />
                )}
            </Field>
            <div id={said} aria-live="polite" className="flex flex-col gap-3 empty:hidden">
                {text.trim() !== '' && (
                    <>
                        {theme && (
                            <div className="flex flex-col gap-1.5">
                                <span className="text-[12.5px] font-medium [overflow-wrap:anywhere]">{theme.name}</span>
                                <ThemePicture theme={theme} own />
                            </div>
                        )}
                        <Lines problems={problems} className="text-danger-fg" />
                        <Lines problems={skipped} className="text-fg-muted" after=" It is left out." />
                    </>
                )}
            </div>
            <div className="flex justify-end gap-2">
                <Button variant="default" onClick={close}>
                    Cancel
                </Button>
                <Button
                    disabled={!theme}
                    onClick={() => {
                        if (theme) onUse(theme);
                        close();
                    }}
                >
                    Use this theme
                </Button>
            </div>
        </Dialog>
    );
}

/** At most five: a wrong paste, such as a whole page of text, would name every line. */
function Lines({ problems, className, after = '' }: { problems: Problem[]; className: string; after?: string }) {
    if (problems.length === 0) return null;
    return (
        <ul className={`flex flex-col gap-1 text-[12px] leading-4 [overflow-wrap:anywhere] ${className}`}>
            {problems.slice(0, 5).map(({ line, message }, index) => (
                <li key={index}>
                    {line !== null && <span className="nums font-medium">Line {line}: </span>}
                    {message}
                    {after}
                </li>
            ))}
            {problems.length > 5 && <li>And {problems.length - 5} more.</li>}
        </ul>
    );
}
