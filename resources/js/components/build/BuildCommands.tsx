import { router } from '@inertiajs/react';
import { useId, useState, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Field, TextArea, ValidationMessage } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { Download, Key, Lock, Terminal } from '@/components/icons';
import { Custom, quietLink } from '@/components/php/Rows';
import { OpenRow, PlainRow } from '@/components/PhoneRows';
import { useRoomy } from '@/hooks/useWide';
import { authProblem, commandWords, type BuildDraft } from '@/lib/buildSettings';
import { cn } from '@/lib/cn';
import type { BuildCommandKey, SiteBuild, SiteDetail } from '@/types/models';

interface RowProps {
    of: BuildCommandKey;
    build: SiteBuild;
    value: string;
    onChange: (value: string) => void;
    error?: string;
    locked: boolean;
}

const NONE = 'No command';
/** A longer command would take two lines in a link. */
const SHORT = 40;

/** The commands of a build, and the sign-in for its private packages. */
export function BuildCommands({
    site,
    build,
    draft,
    onChange,
    errors,
    locked,
}: {
    site: SiteDetail;
    build: SiteBuild;
    draft: BuildDraft;
    onChange: (commands: Partial<BuildDraft['commands']>) => void;
    errors: Record<string, string | undefined>;
    locked: boolean;
}) {
    const here = build.builds_on === 'server';
    const roomy = useRoomy();
    // GitHub installs the packages with the build file, so there the first one says nothing.
    const shown: BuildCommandKey[] = here ? ['install', 'before_live', 'after_live'] : ['before_live', 'after_live'];
    const Row = roomy ? WideRow : PhoneRow;
    const own = shown.some((key) => build.commands[key].custom);
    return (
        <Card as="section" aria-labelledby="build-commands-title" className="flex-1">
            <CardHeader
                id="build-commands-title"
                title="Commands"
                icon="terminal"
                beside
                description={here && !own && 'Sokmo filled them in'}
            />
            <div className="divide-y divide-line-muted border-t border-line-muted">
                {shown.map((key) => (
                    <Row
                        key={key}
                        of={key}
                        build={build}
                        value={draft.commands[key]}
                        onChange={(value) => onChange({ [key]: value })}
                        error={errors[key]}
                        locked={locked}
                    />
                ))}
                {here && <PrivatePackages site={site} saved={build.has_composer_auth} locked={locked} />}
            </div>
        </Card>
    );
}

/** The field with what stands under it. */
function CommandField({
    of,
    build,
    value,
    onChange,
    error,
    locked,
    id,
    first = false,
}: RowProps & { id: string; first?: boolean }) {
    const { suggestion, value: saved } = build.commands[of];
    const text = value.trim();
    const back = suggestion !== null && text !== suggestion;
    return (
        <div className="flex min-w-0 flex-col gap-1.5">
            <TextArea
                id={id}
                rows={1}
                value={value}
                disabled={locked}
                data-autofocus={first || undefined}
                placeholder={suggestion ?? NONE}
                autoCapitalize="none"
                autoComplete="off"
                spellCheck={false}
                aria-describedby={cn(`${id}-about`, error && `${id}-error`)}
                aria-invalid={Boolean(error) || undefined}
                onChange={({ target }) => onChange(target.value)}
                className="min-h-8! resize-none py-[5px]! pointer-coarse:min-h-11! [field-sizing:content] [overflow-wrap:anywhere]"
            />
            {error && <ValidationMessage id={`${id}-error`}>{error}</ValidationMessage>}
            {of === 'install' && back && (
                <p className="max-w-lg text-[12px] leading-4 text-pretty text-fg-muted">
                    Sokmo downloads the packages first. This runs after it.
                </p>
            )}
            {(back || (suggestion === null && text !== (saved ?? ''))) && !locked && (
                <p className="flex justify-end text-right text-[12px] leading-4">
                    <button
                        type="button"
                        className={cn(quietLink, 'min-w-0 text-right [overflow-wrap:anywhere]')}
                        onClick={() => onChange(suggestion ?? saved ?? '')}
                    >
                        {suggestion === null ? (
                            <>
                                Undo<span className="sr-only"> {commandWords[of].name}</span>
                            </>
                        ) : (
                            <>
                                Back to{' '}
                                {suggestion.length > SHORT ? (
                                    <span title={suggestion}>the suggested command</span>
                                ) : (
                                    <span className="font-mono text-[11.5px]">{suggestion}</span>
                                )}
                            </>
                        )}
                    </button>
                </p>
            )}
        </div>
    );
}

function WideRow(row: RowProps) {
    const id = useId();
    const { name, about } = commandWords[row.of];
    const { custom, suggestion } = row.build.commands[row.of];
    return (
        <div className="grid grid-cols-[200px_minmax(0,1fr)] items-start gap-5 px-4 py-3.5">
            <div>
                <label htmlFor={id} className="flex items-center gap-2 text-[13px] leading-5 font-medium text-fg">
                    {name}
                    {custom && suggestion !== null && <Custom />}
                </label>
                <p id={`${id}-about`} className="max-w-lg text-[12px] leading-4 text-pretty text-fg-muted">
                    {about}
                </p>
            </div>
            <CommandField {...row} id={id} />
        </div>
    );
}

function PhoneRow(row: RowProps) {
    const id = useId();
    const [open, setOpen] = useState(false);
    const { name, about } = commandWords[row.of];
    const { value: saved } = row.build.commands[row.of];
    const text = row.value.trim();
    const changed = text !== (saved ?? '');
    const said = row.error ?? (text || NONE);
    if (row.locked) return <PlainRow name={name} value={text || NONE} mono={Boolean(text)} />;
    return (
        <div>
            <OpenRow
                name={name}
                value={changed ? 'Not saved' : undefined}
                note={said}
                bad={Boolean(row.error)}
                onClick={() => setOpen(true)}
            />
            <Dialog open={open} onClose={() => setOpen(false)} title={name}>
                <div className="flex flex-col gap-4">
                    <div className="flex flex-col gap-1.5">
                        <label htmlFor={id} className="sr-only">
                            {name}
                        </label>
                        <p id={`${id}-about`} className="text-[13px] leading-5 text-pretty text-fg-muted">
                            {about}
                        </p>
                        <CommandField {...row} id={id} first />
                    </div>
                    <div className="flex justify-end">
                        <Button onClick={() => setOpen(false)}>Done</Button>
                    </div>
                </div>
            </Dialog>
        </div>
    );
}

const PRIVATE = 'Private packages';
const EXAMPLE =
    '{\n  "http-basic": {\n    "packages.example.com": {\n      "username": "",\n      "password": ""\n    }\n  }\n}';

function PrivatePackages({ site, saved, locked }: { site: SiteDetail; saved: boolean; locked: boolean }) {
    const [open, setOpen] = useState(false);
    const roomy = useRoomy();
    const about = saved ? 'A sign-in is saved.' : 'Only if Composer asks for a sign-in.';
    return (
        <div>
            {roomy || locked ? (
                <div className="grid grid-cols-[200px_minmax(0,1fr)] items-center gap-5 px-4 py-3.5 max-sm:grid-cols-1 max-sm:gap-1">
                    <h3 className="text-[13px] leading-5 font-medium text-fg">{PRIVATE}</h3>
                    <div className="flex items-center gap-3">
                        <p className="min-w-0 flex-1 text-[12.5px] leading-[18px] text-fg-muted">{about}</p>
                        {!locked && (
                            <Button size="sm" variant="default" aria-haspopup="dialog" onClick={() => setOpen(true)}>
                                {saved ? 'Change' : 'Add'}
                                <span className="sr-only"> the sign-in for private packages</span>
                            </Button>
                        )}
                    </div>
                </div>
            ) : (
                <OpenRow name={PRIVATE} note={about} onClick={() => setOpen(true)} />
            )}
            <SignIn site={site} saved={saved} open={open} onClose={() => setOpen(false)} />
        </div>
    );
}

function SignIn({
    site,
    saved,
    open,
    onClose,
}: {
    site: SiteDetail;
    saved: boolean;
    open: boolean;
    onClose: () => void;
}) {
    const [text, setText] = useState('');
    const [error, setError] = useState<string>();
    const [other, setOther] = useState<string>();
    const [saving, setSaving] = useState<'save' | 'remove'>();

    function close() {
        // It is written and never shown again, also not to the person who comes back to this dialog.
        setText('');
        setError(undefined);
        setOther(undefined);
        onClose();
    }
    function send(composer_auth: string | null) {
        router.put(
            `/sites/${site.id}/build`,
            { composer_auth },
            {
                preserveScroll: true,
                onStart: () => {
                    setSaving(composer_auth === null ? 'remove' : 'save');
                    setError(undefined);
                    setOther(undefined);
                },
                onSuccess: close,
                onError: (said) => {
                    setError(said.composer_auth);
                    setOther(said.build);
                },
                onFinish: () => setSaving(undefined),
            },
        );
    }
    function submit(event: FormEvent) {
        event.preventDefault();
        const problem = authProblem(text);
        if (problem) setError(problem);
        else send(text.trim());
    }

    return (
        <Dialog
            open={open}
            onClose={close}
            locked={Boolean(saving)}
            title="Sign-in for private packages"
            className="w-[min(540px,calc(100vw-2rem))]"
        >
            <form noValidate onSubmit={submit} className="flex flex-col gap-4 text-[12.5px]">
                <WhoGetsIt />
                <Field
                    label="Content of auth.json"
                    hint={
                        saved
                            ? 'The saved one is never shown. What you paste here takes its place.'
                            : 'Composer has it on your computer. Once saved, it is never shown again.'
                    }
                    error={error}
                >
                    {({ id, describedBy, invalid }) => (
                        <TextArea
                            id={id}
                            data-autofocus
                            rows={8}
                            value={text}
                            placeholder={EXAMPLE}
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            autoCapitalize="none"
                            autoComplete="off"
                            spellCheck={false}
                            onChange={({ target }) => {
                                setText(target.value);
                                setError(undefined);
                            }}
                            className="[overflow-wrap:anywhere]"
                        />
                    )}
                </Field>
                <FormAlert messages={[other]} />
                <ActionBar cancel={close} busy={Boolean(saving)}>
                    {saved && (
                        <Button
                            variant="default"
                            className="order-first sm:mr-auto"
                            disabled={saving === 'save'}
                            loading={saving === 'remove'}
                            loadingText="Removing"
                            onClick={() => send(null)}
                        >
                            Remove
                        </Button>
                    )}
                    <Button
                        type="submit"
                        disabled={saving === 'remove'}
                        loading={saving === 'save'}
                        loadingText="Saving"
                    >
                        Save
                    </Button>
                </ActionBar>
            </form>
        </Dialog>
    );
}

/** The sign-in goes to the download and stops there. */
function WhoGetsIt() {
    const tile = 'grid size-[34px] shrink-0 place-items-center rounded-lg border';
    return (
        <div className="rounded-[10px] border border-line bg-inset px-3.5 py-3.5">
            <div aria-hidden="true" className="mx-auto mb-3 flex max-w-[320px] items-center">
                <span className={cn(tile, 'border-line-strong bg-raised text-fg-2')}>
                    <Key size={16} />
                </span>
                <i className="h-0.5 flex-1 bg-success-emphasis" />
                <span className={cn(tile, 'border-success-line bg-success-muted text-success-fg')}>
                    <Download size={16} />
                </span>
                <i className="h-0 flex-1 border-t-2 border-dashed border-line-strong" />
                <Lock size={14} className="mx-1.5 shrink-0 text-fg-muted" />
                <i className="h-0 flex-1 border-t-2 border-dashed border-line-strong" />
                <span className={cn(tile, 'border-line bg-panel text-fg-subtle')}>
                    <Terminal size={16} />
                </span>
            </div>
            <p className="text-center text-[12.5px] leading-[18px] text-pretty text-fg-2">
                Only Sokmo’s own download step uses it. No command and no package of the app sees it.
            </p>
        </div>
    );
}
