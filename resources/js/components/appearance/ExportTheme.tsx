import { useState } from 'react';

import { CopyButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { notify } from '@/lib/toasts';
import type { Theme } from '@/lib/theme';
import { saveTheme, shareable, themeFileName, themeText } from '@/lib/themeFile';

import { ThemePicture } from './ThemePicture';

/** A theme as a file or as text, to send to somebody. Null: closed. */
export function ExportTheme({ theme, own, onClose }: { theme: Theme | null; own: boolean; onClose: () => void }) {
    // It keeps what it shows while it slides out.
    const [last, setLast] = useState(theme);
    if (theme && theme !== last) setLast(theme);
    return (
        <Dialog
            open={theme !== null}
            onClose={onClose}
            title={`Export ${last?.name ?? ''}`}
            description="A small file with a name and colours. Nothing about you or your servers is in it."
            closeButton
            className="sm:w-[min(620px,calc(100vw-2rem))]!"
        >
            {last && <Content theme={last} own={own} onDone={onClose} />}
        </Dialog>
    );
}

function Content({ theme, own, onDone }: { theme: Theme; own: boolean; onDone: () => void }) {
    const text = themeText(theme);
    const share = shareable(theme);
    return (
        <>
            <div className="grid gap-3 sm:grid-cols-[minmax(0,1fr)_minmax(0,17rem)]">
                <div className="self-start rounded-lg border border-line bg-subtle p-1.5">
                    <ThemePicture theme={theme} own={own} />
                    <p className="truncate px-1 pt-2 pb-1 font-mono text-[12px] text-fg-2">
                        {themeFileName(theme.name)}
                    </p>
                </div>
                <div className="relative min-w-0">
                    <pre
                        tabIndex={0}
                        aria-label="The theme as text"
                        className="focus-inset h-full overflow-x-auto rounded-lg border border-code-line bg-code px-3 py-2.5 font-mono text-[11.5px] leading-[18px] text-code-fg select-all"
                    >
                        {text}
                    </pre>
                </div>
            </div>
            <div className="flex flex-wrap justify-end gap-2 max-sm:flex-col-reverse max-sm:[&>*]:w-full">
                <CopyButton value={text} label="Copy as text" />
                {share && (
                    <Button variant="default" onClick={() => saveTheme(theme)}>
                        Download file
                    </Button>
                )}
                <Button
                    onClick={() => {
                        if (!share) {
                            saveTheme(theme);
                            return onDone();
                        }
                        navigator.share(share).then(onDone, (error: unknown) => {
                            // Closing the sheet is no error.
                            if (error instanceof DOMException && error.name === 'AbortError') return;
                            notify(
                                'error',
                                'This phone did not open its share sheet. Download the file or copy the text.',
                            );
                        });
                    }}
                >
                    {share ? 'Share' : 'Download file'}
                </Button>
            </div>
        </>
    );
}
