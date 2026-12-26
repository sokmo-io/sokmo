import { useState } from 'react';

import { CopyButton } from '@/components/Actions';
import { Dialog } from '@/components/Dialog';
import { Field, TextArea } from '@/components/Field';
import { printTheme, type Theme } from '@/lib/theme';

/** Copies the theme as text. A browser that does not allow it gets the text to copy by hand. */
export function CopyTheme({ theme }: { theme: Theme }) {
    const [byHand, setByHand] = useState(false);
    const text = printTheme(theme);
    return (
        <>
            <CopyButton size="sm" value={text} aria-label="Copy this theme as text" onRefused={() => setByHand(true)} />
            <Dialog
                open={byHand}
                onClose={() => setByHand(false)}
                title="Copy this theme"
                description="This browser does not let Sokmo copy. The text is selected: copy it by hand."
                closeButton
                className="sm:w-[min(520px,calc(100vw-2rem))]!"
            >
                <Field label="Theme">
                    {({ id }) => (
                        <TextArea
                            id={id}
                            data-autofocus
                            readOnly
                            rows={text.split('\n').length}
                            value={text}
                            onFocus={(event) => event.currentTarget.select()}
                        />
                    )}
                </Field>
            </Dialog>
        </>
    );
}
