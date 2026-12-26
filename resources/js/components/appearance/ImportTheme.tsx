import { useId, useRef, useState, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { Field, TextArea, TextInput } from '@/components/Field';
import { Clipboard, Download } from '@/components/icons';
import { cn } from '@/lib/cn';
import { formatList } from '@/lib/format';
import { derive, menuLook, movedAccent, readyThemes, toOklch, type Move, type Problem, type Theme } from '@/lib/theme';
import { freeName, MOST_THEMES, nameProblem, readTheme, readThemeFile, type Read } from '@/lib/themeFile';

import { Became } from './ColourField';
import { ThemePicture } from './ThemePicture';

const because: Record<Move['why'], string> = {
    read: 'so that all words can be read',
    calm: 'so that warnings stand out',
    apart: 'so that cards stand out',
};

const readyNames = readyThemes.map((ready) => ready.name);

interface ImportProps {
    open: boolean;
    onClose: () => void;
    /** The names of the own themes. */
    names: string[];
    onAdd: (theme: Theme) => void;
}

/** From a file, dropped or chosen, or from text. The same dialog then shows it, and nothing changes before "Add theme". */
export function ImportTheme({ open, onClose, names, onAdd }: ImportProps) {
    const [text, setText] = useState('');
    const [refused, setRefused] = useState<{ from: string | null; read: Read } | null>(null);
    const [shown, setShown] = useState<Extract<Read, { theme: Theme }> | null>(null);
    const [name, setName] = useState('');

    function take(read: Read, from: string | null) {
        if (!read.theme) return setRefused({ from, read });
        setRefused(null);
        setShown(read);
        setName(freeName(read.theme.name, [...names, ...readyNames]));
    }
    function close() {
        setText('');
        setRefused(null);
        setShown(null);
        onClose();
    }
    return (
        <Dialog
            open={open}
            onClose={close}
            title={shown ? 'Add this theme?' : 'Import a theme'}
            description={shown ? undefined : 'Sokmo shows it first. Nothing changes before you add it.'}
            closeButton
            className="sm:w-[min(620px,calc(100vw-2rem))]!"
        >
            {shown ? (
                <Preview
                    read={shown}
                    name={name}
                    setName={setName}
                    full={names.length >= MOST_THEMES}
                    names={names}
                    onBack={() => setShown(null)}
                    onAdd={() => {
                        onAdd({ ...shown.theme, name });
                        close();
                    }}
                />
            ) : (
                <Choose
                    text={text}
                    setText={(next) => {
                        setText(next);
                        setRefused(null);
                    }}
                    refused={refused}
                    onRead={take}
                />
            )}
        </Dialog>
    );
}

function Choose({
    text,
    setText,
    refused,
    onRead,
}: {
    text: string;
    setText: (text: string) => void;
    refused: { from: string | null; read: Read } | null;
    onRead: (read: Read, from: string | null) => void;
}) {
    const id = useId();
    const input = useRef<HTMLInputElement>(null);
    const [over, setOver] = useState(false);
    const file = refused?.from != null && !refused.read.theme ? refused : null;
    const pasted = refused?.from === null && !refused.read.theme ? refused.read : null;

    async function open(one: File | undefined) {
        if (one) onRead(await readThemeFile(one), one.name);
    }
    return (
        <>
            <div
                onDragOver={(event) => {
                    event.preventDefault();
                    setOver(true);
                }}
                onDragLeave={() => setOver(false)}
                onDrop={(event) => {
                    event.preventDefault();
                    setOver(false);
                    void open(event.dataTransfer.files[0]);
                }}
                className={cn(
                    'flex flex-col items-center gap-3 rounded-lg border border-dashed px-4 py-6 text-center transition-colors duration-[120ms]',
                    over
                        ? 'border-accent-fg bg-accent-muted'
                        : file
                          ? 'border-danger-fg bg-subtle'
                          : 'border-line-strong bg-subtle',
                )}
            >
                <Download size={24} aria-hidden="true" className="text-fg-muted" />
                <p className="text-[13px] font-medium pointer-coarse:hidden">Drop a theme file here</p>
                {/* No ending is asked for: file pickers on phones do not know .toml. What is in it counts. */}
                <input
                    ref={input}
                    type="file"
                    aria-label="Theme file"
                    tabIndex={-1}
                    className="sr-only"
                    onChange={(event) => {
                        const one = event.target.files?.[0];
                        event.target.value = '';
                        void open(one);
                    }}
                />
                <Button
                    variant="default"
                    data-autofocus
                    aria-describedby={file ? `${id}-file` : undefined}
                    onClick={() => input.current?.click()}
                >
                    {file ? 'Choose another file' : 'Choose a file'}
                </Button>
                <div id={`${id}-file`} role="status" className="empty:hidden">
                    {file && !file.read.theme && (
                        <Refused what={file.from ?? 'This'} why={file.read.why} lines={file.read.lines} />
                    )}
                </div>
            </div>
            <Field label="Or paste the text">
                {({ id: field }) => (
                    <TextArea
                        id={field}
                        rows={4}
                        value={text}
                        placeholder={'name = "Harbour"\n\n[colors]\nbackground = "#0f1720"'}
                        spellCheck={false}
                        aria-describedby={`${id}-text`}
                        aria-invalid={pasted !== null || undefined}
                        onChange={(event) => setText(event.target.value)}
                        onPaste={(event) => {
                            const whole = event.clipboardData.getData('text');
                            const read = readTheme(whole);
                            // A whole theme needs no second press. The rest stays in the field, to be repaired.
                            if (text.trim() === '' && read.theme) {
                                event.preventDefault();
                                setText(whole);
                                onRead(read, null);
                            }
                        }}
                    />
                )}
            </Field>
            <div id={`${id}-text`} role="status" className="-mt-2 empty:hidden">
                {pasted && !pasted.theme && <Refused what="This text" why={pasted.why} lines={pasted.lines} />}
            </div>
            <div className="flex justify-end gap-2">
                <Button icon={Clipboard} disabled={text.trim() === ''} onClick={() => onRead(readTheme(text), null)}>
                    Show theme
                </Button>
            </div>
        </>
    );
}

/** One sentence, and at most five lines of the file. */
function Refused({ what, why, lines }: { what: string; why: string; lines: Problem[] }) {
    return (
        <div className="flex flex-col gap-1.5 text-[12.5px] leading-[18px] text-danger-fg">
            <p className="font-medium [overflow-wrap:anywhere]">
                {what} is not a theme: {why}.
            </p>
            <Lines problems={lines} />
        </div>
    );
}

function Lines({ problems, className }: { problems: Problem[]; className?: string }) {
    if (problems.length === 0) return null;
    return (
        <ul className={cn('flex flex-col gap-1 text-left text-[12px] leading-4 [overflow-wrap:anywhere]', className)}>
            {problems.slice(0, 5).map(({ line, message }, index) => (
                <li key={index}>
                    {line !== null && <span className="nums font-medium">Line {line}: </span>}
                    {message}
                </li>
            ))}
            {problems.length > 5 && <li>And {problems.length - 5} more.</li>}
        </ul>
    );
}

function Preview({
    read,
    name,
    setName,
    names,
    full,
    onBack,
    onAdd,
}: {
    read: Extract<Read, { theme: Theme }>;
    name: string;
    setName: (name: string) => void;
    names: string[];
    full: boolean;
    onBack: () => void;
    onAdd: () => void;
}) {
    const theme = { ...read.theme, name };
    const { moved } = derive(theme, true);
    const accent = movedAccent(theme, true)[0];
    const menu = menuLook(theme)?.moved;
    const problem = nameProblem(name, names);
    const came = read.theme.name;
    const renamed = !problem && name !== came && freeName(came, [...names, ...readyNames]) !== came;
    return (
        <>
            <div className="rounded-lg border border-line bg-subtle p-1.5">
                <ThemePicture theme={theme} own large />
            </div>
            <Field label="Name" error={problem} hint={renamed ? `There is a “${came}” already.` : undefined}>
                {({ id, describedBy, invalid }) => (
                    <TextInput
                        id={id}
                        value={name}
                        maxLength={40}
                        autoComplete="off"
                        aria-describedby={describedBy}
                        aria-invalid={invalid || undefined}
                        onChange={(event) => setName(event.target.value)}
                    />
                )}
            </Field>
            {(moved.length > 0 || menu || accent) && (
                <Notes title="Changed by Sokmo">
                    {moved.map(({ part, to, now, why }) => (
                        <Became key={part} colour={to}>
                            {part === 'page' ? 'Page' : 'Card'} made {now}, {because[why]}
                        </Became>
                    ))}
                    {menu && (
                        <Became colour={menu.to}>
                            Menu made {menu.now}, {because[menu.why]}
                        </Became>
                    )}
                    {accent && (
                        <Became colour={accent.colour}>
                            Accent made {toOklch(accent.colour)[0] > toOklch(theme.accent)[0] ? 'lighter' : 'darker'},
                            so that {formatList(accent.parts)} can be {accent.parts.includes('marks') ? 'seen' : 'read'}
                        </Became>
                    )}
                </Notes>
            )}
            {(read.left.length > 0 || read.newer) && (
                <Notes title="Left out">
                    {read.newer && <span>This file is from a newer Sokmo.</span>}
                    <Lines problems={read.left} />
                </Notes>
            )}
            {full && (
                <p role="status" className="text-[12.5px] text-attention-fg">
                    You have {MOST_THEMES} themes. Remove one first.
                </p>
            )}
            <div className="flex justify-end gap-2">
                <Button variant="default" onClick={onBack}>
                    Back
                </Button>
                <Button data-autofocus disabled={full || problem !== undefined} onClick={onAdd}>
                    Add theme
                </Button>
            </div>
        </>
    );
}

function Notes({ title, children }: { title: string; children: ReactNode }) {
    return (
        <div className="flex flex-col gap-1.5 text-[12px] leading-[18px] text-fg-muted">
            <p className="font-medium text-fg-2">{title}</p>
            {children}
        </div>
    );
}
