import { http } from '@inertiajs/react';
import { useId, useRef, useState, type FormEvent } from 'react';

import { Button } from '@/components/Button';
import { Checkbox } from '@/components/Checkbox';
import { Dialog } from '@/components/Dialog';
import { control, Field, TextInput, ValidationMessage } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { Picture } from '@/components/icons';
import { whyRefused } from '@/components/status-page/ImageField';
import { cn } from '@/lib/cn';
import { logoSource, questions } from '@/lib/visitors';
import type { PublicId } from '@/types/models';
import type { OwnPage, VisitorQuestion } from '@/types/pages';

import { VisitorWindow } from './Pictures';

const MOST = 1024 * 1024;

interface PageEditorProps {
    question: VisitorQuestion;
    server: PublicId;
    address: string;
    page: OwnPage | null;
    /** The other question shows this same page now. */
    same: boolean;
    saving: boolean;
    errors: Record<string, string>;
    onClose: () => void;
    /** Null is the standard page. */
    onSave: (page: OwnPage | null, same: boolean) => void;
}

const heading = 'text-[12.5px] font-medium text-fg';

/** The owner's own words and logo for the short page, beside what visitors will see. */
export function PageEditor({
    question,
    ...form
}: Omit<PageEditorProps, 'question'> & { question: VisitorQuestion | null }) {
    return (
        <Dialog
            open={question !== null}
            onClose={form.onClose}
            locked={form.saving}
            title="The short page"
            className="w-[min(860px,calc(100vw-2rem))]"
        >
            {question && <Editor key={question} question={question} {...form} />}
        </Dialog>
    );
}

function Editor({ question, server, address, page, same: wasSame, saving, errors, onClose, onSave }: PageEditorProps) {
    const [usualTitle, usualText] = questions[question].standard;
    const usual: OwnPage = { title: usualTitle, text: usualText, logo: null };
    const [draft, setDraft] = useState<OwnPage>(page ?? usual);
    const [same, setSame] = useState(wasSame);
    const sameId = useId();
    const standard = draft.title.trim() === usualTitle && draft.text.trim() === usualText && !draft.logo;
    const change = (part: Partial<OwnPage>) => setDraft((last) => ({ ...last, ...part }));

    function submit(event: FormEvent) {
        event.preventDefault();
        if (!saving) onSave(standard ? null : draft, same);
    }

    return (
        <form onSubmit={submit} aria-busy={saving} className="grid gap-5">
            <div className="grid gap-4 sm:grid-cols-[minmax(0,1fr)_minmax(0,1.25fr)] sm:gap-6">
                <div className="grid grid-rows-[auto_1fr] gap-1.5 sm:order-last">
                    <span className={heading}>Visitors see this</span>
                    <VisitorWindow
                        large
                        className="min-h-[200px] sm:min-h-[290px]"
                        seen={{
                            question,
                            address,
                            answer: 'page',
                            page: draft,
                            logo: draft.logo ? logoSource(server, draft.logo) : undefined,
                        }}
                    />
                </div>
                <div className="grid content-start gap-3.5">
                    <LogoField
                        server={server}
                        logo={draft.logo}
                        error={errors.logo}
                        onChange={(logo) => change({ logo })}
                    />
                    <Field label="Title" error={errors.title}>
                        {({ id, describedBy, invalid }) => (
                            <TextInput
                                id={id}
                                aria-describedby={describedBy}
                                aria-invalid={invalid}
                                required
                                maxLength={80}
                                value={draft.title}
                                onChange={(event) => change({ title: event.target.value })}
                            />
                        )}
                    </Field>
                    <Field label="Text" error={errors.text}>
                        {({ id, describedBy, invalid }) => (
                            <textarea
                                id={id}
                                aria-describedby={describedBy}
                                aria-invalid={invalid}
                                maxLength={400}
                                rows={3}
                                className={cn(control, 'resize-y py-1.5')}
                                value={draft.text}
                                onChange={(event) => change({ text: event.target.value })}
                            />
                        )}
                    </Field>
                    <label
                        htmlFor={sameId}
                        className="flex cursor-pointer items-center gap-2.5 text-[12.5px] leading-5 text-fg pointer-coarse:min-h-9"
                    >
                        <Checkbox id={sameId} checked={same} onCheckedChange={setSame} />
                        {question === 'domain'
                            ? 'Show the same page at the IP address'
                            : 'Show the same page at a domain without a site'}
                    </label>
                    {/* On a phone the bar below has room for two buttons. */}
                    {!standard && (
                        <Button
                            variant="default"
                            disabled={saving}
                            onClick={() => setDraft(usual)}
                            className="justify-self-start sm:hidden"
                        >
                            Back to the standard page
                        </Button>
                    )}
                </div>
            </div>
            <FormAlert messages={[errors.visitors]} />
            <div className="action-bar flex items-center justify-end gap-2">
                {!standard && (
                    <Button
                        variant="invisible"
                        disabled={saving}
                        onClick={() => setDraft(usual)}
                        className="mr-auto -ml-3 max-sm:hidden"
                    >
                        Back to the standard page
                    </Button>
                )}
                <Button variant="default" disabled={saving} onClick={onClose}>
                    Cancel
                </Button>
                <Button type="submit" variant="primary" loading={saving} loadingText="Saving">
                    Save page
                </Button>
            </div>
        </form>
    );
}

/** The server draws the picture again at once, so what stands here is what visitors will get. */
function LogoField({
    server,
    logo,
    error,
    onChange,
}: {
    server: PublicId;
    logo: string | null;
    error?: string;
    onChange: (logo: string | null) => void;
}) {
    const id = useId();
    const input = useRef<HTMLInputElement>(null);
    const [busy, setBusy] = useState(false);
    const [file, setFile] = useState<string | null>(null);
    const [refused, setRefused] = useState<string | null>(null);
    const problem = refused ?? error;

    async function choose(chosen: File) {
        if (chosen.size > MOST) {
            setRefused('Choose a picture of at most 1 MB.');
            return;
        }
        setBusy(true);
        setRefused(null);
        try {
            const data = new FormData();
            data.set('file', chosen);
            const response = await http.getClient().request({
                method: 'post',
                url: `/servers/${server}/visitors/logos`,
                data,
                headers: { Accept: 'application/json' },
            });
            onChange((JSON.parse(response.data) as { logo: string }).logo);
            setFile(chosen.name);
        } catch (failure) {
            setRefused(whyRefused(failure));
        } finally {
            setBusy(false);
        }
    }

    return (
        <div role="group" aria-labelledby={`${id}-label`} className="grid gap-1.5">
            <span id={`${id}-label`} className={heading}>
                Logo
            </span>
            <div className="flex items-center gap-3 rounded-lg border border-line px-2.5 py-2">
                {logo ? (
                    <img
                        src={logoSource(server, logo)}
                        alt=""
                        className="h-10 max-w-[72px] min-w-0 shrink-0 object-contain"
                    />
                ) : (
                    <span className="grid size-10 shrink-0 place-items-center rounded-lg border border-dashed border-line-strong text-fg-muted">
                        <Picture size={18} aria-hidden="true" />
                    </span>
                )}
                <span className="min-w-0 flex-1 text-[12.5px]">
                    <span className="-my-1 block truncate py-1 leading-5 font-medium text-fg">
                        {logo ? (file ?? 'Your logo') : 'No logo yet'}
                    </span>
                    <span id={`${id}-hint`} className="block text-[12px] leading-4 text-fg-muted">
                        {logo ? 'Shown 56 px high' : 'PNG, JPEG or WebP'}
                    </span>
                </span>
                <input
                    ref={input}
                    type="file"
                    accept="image/png,image/jpeg,image/webp"
                    aria-label="Logo"
                    tabIndex={-1}
                    className="sr-only"
                    onChange={(event) => {
                        const chosen = event.target.files?.[0];
                        // The same file can be chosen again after it was removed.
                        event.target.value = '';
                        if (chosen) void choose(chosen);
                    }}
                />
                <span className="flex shrink-0 items-center">
                    {logo && (
                        <Button
                            variant="invisible"
                            onClick={() => {
                                setRefused(null);
                                onChange(null);
                            }}
                            className="px-2"
                        >
                            Remove<span className="sr-only"> the logo</span>
                        </Button>
                    )}
                    <Button
                        variant="default"
                        loading={busy}
                        aria-describedby={cn(`${id}-hint`, problem && `${id}-error`)}
                        onClick={() => input.current?.click()}
                    >
                        {logo ? 'Change' : 'Choose'}
                        <span className="sr-only"> the logo</span>
                    </Button>
                </span>
            </div>
            {problem && <ValidationMessage id={`${id}-error`}>{problem}</ValidationMessage>}
        </div>
    );
}
