import { http } from '@inertiajs/react';
import { HttpResponseError } from '@inertiajs/core';
import { useId, useRef, useState } from 'react';

import { Button } from '@/components/Button';
import { ValidationMessage } from '@/components/Field';
import { cn } from '@/lib/cn';
import type { StatusPageImage, StatusPageImageKind } from '@/types/models';

const MOST = 1024 * 1024;

interface ImageFieldProps {
    kind: StatusPageImageKind;
    label: string;
    hint: string;
    image?: StatusPageImage;
    error?: string;
    onChoose: (file: File, image: StatusPageImage) => void;
    onRemove: () => void;
}

/** What the server says about a file it does not take. */
export function whyRefused(error: unknown): string {
    if (error instanceof HttpResponseError) {
        if (error.response.status === 429) return 'Too many pictures at once. Wait a minute, then try again.';
        if (error.response.status === 422) {
            const { errors } = JSON.parse(error.response.data) as { errors?: Record<string, string | string[]> };
            const first = Object.values(errors ?? {}).flat()[0];
            if (first) return first;
        }
    }
    return 'Couldn’t check the picture. Try again.';
}

/** The server cleans the file at once, so the preview shows what will be saved. It keeps nothing yet. */
export function ImageField({ kind, label, hint, image, error, onChoose, onRemove }: ImageFieldProps) {
    const id = useId();
    const input = useRef<HTMLInputElement>(null);
    const [busy, setBusy] = useState(false);
    const [refused, setRefused] = useState<string | null>(null);
    const problem = refused ?? error;

    async function choose(file: File) {
        if (file.size > MOST) {
            setRefused('Choose a picture of at most 1 MB.');
            return;
        }
        setBusy(true);
        setRefused(null);
        try {
            const data = new FormData();
            data.set('kind', kind);
            data.set('file', file);
            const response = await http.getClient().request({
                method: 'post',
                url: '/status-pages/images/preview',
                data,
                headers: { Accept: 'application/json' },
            });
            onChoose(file, JSON.parse(response.data) as StatusPageImage);
        } catch (failure) {
            setRefused(whyRefused(failure));
        } finally {
            setBusy(false);
        }
    }

    return (
        <div role="group" aria-labelledby={`${id}-label`} className="flex flex-col gap-1.5">
            <span id={`${id}-label`} className="text-[12.5px] font-medium text-fg">
                {label}
            </span>
            <div className="flex flex-wrap items-center gap-2.5">
                {image && (
                    <span
                        className={cn(
                            'grid h-10 max-w-44 min-w-10 place-items-center rounded-md border border-line px-1.5',
                            kind === 'logo_dark' ? 'bg-[#0b0d10]' : 'bg-white',
                        )}
                    >
                        <img src={image.src} alt="" className="max-h-7 max-w-full object-contain" />
                    </span>
                )}
                <input
                    ref={input}
                    type="file"
                    accept="image/png,image/jpeg,image/webp"
                    aria-label={label}
                    tabIndex={-1}
                    className="sr-only"
                    onChange={(event) => {
                        const file = event.target.files?.[0];
                        // The same file can be chosen again after it was removed.
                        event.target.value = '';
                        if (file) void choose(file);
                    }}
                />
                <Button
                    variant="default"
                    loading={busy}
                    loadingText="Checking"
                    aria-invalid={Boolean(problem)}
                    aria-describedby={cn(`${id}-hint`, problem && `${id}-error`)}
                    onClick={() => input.current?.click()}
                >
                    {image ? 'Replace' : 'Choose a picture'}
                    <span className="sr-only">, {label}</span>
                </Button>
                {image && (
                    <Button
                        variant="invisible"
                        onClick={() => {
                            setRefused(null);
                            onRemove();
                        }}
                    >
                        Remove<span className="sr-only">, {label}</span>
                    </Button>
                )}
            </div>
            <p id={`${id}-hint`} className="text-[11.5px] leading-normal text-fg-muted">
                {hint}
            </p>
            {problem && <ValidationMessage id={`${id}-error`}>{problem}</ValidationMessage>}
        </div>
    );
}
