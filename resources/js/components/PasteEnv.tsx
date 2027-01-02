import { router } from '@inertiajs/react';
import { useId, useMemo, useRef, useState, type FormEvent } from 'react';

import { PlainSummary } from '@/components/PlainSummary';
import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Checkbox, CheckboxCard } from '@/components/Checkbox';
import { Dialog } from '@/components/Dialog';
import { Field, TextArea } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { cn } from '@/lib/cn';
import { readEnv, type EnvEntry } from '@/lib/env';
import { plural } from '@/lib/format';
import { panelJson, responseStatus } from '@/lib/panelHttp';

/** The server's limit for one save. */
const MOST = 200;

interface Compared {
    key: string;
    state: 'new' | 'changed' | 'same';
    /** Why Sokmo would leave this one as it is. */
    hold?: string;
}

interface PasteEnvProps {
    siteId: string;
    open: boolean;
    /** Text that was pasted somewhere else on the page. */
    initial?: string;
    /** The app runs, so it can be restarted. */
    live: boolean;
    healthPath: string;
    locked?: boolean;
    /** The site's database is on another server, where its login ends with a new address. */
    remoteDatabase?: boolean;
    /** The site runs PHP, which can reach its database without DATABASE_URL. */
    php?: boolean;
    /** The app reads the first of two lines with the same key, and not the last. */
    firstCounts?: boolean;
    onClose: () => void;
}

/** What a new DATABASE_URL does to a database that Sokmo keeps on another server. */
export function MovesDatabase({ live, healthPath, php }: { live: boolean; healthPath: string; php: boolean }) {
    return (
        <p className="text-ui text-attention-fg">
            {live
                ? `Sokmo restarts the app and ends the access to the old database when ${healthPath} answers with the new setting. If it does not, the old setting comes back. If the connection to the server ends meanwhile, this page says which setting is saved.`
                : 'The access to the old database ends when you save this.'}{' '}
            {php && 'The app keeps that access while DB_URL or another DB_ key still leads there. '}
            The old database keeps its data.
        </p>
    );
}

/** A whole .env at once: paste, see what changes, save. The text never leaves this dialog except as the body of a request. */
export function PasteEnv({ open, ...props }: PasteEnvProps) {
    const [busy, setBusy] = useState(false);
    const [step, setStep] = useState<'paste' | 'choose'>('paste');
    if (!open && step !== 'paste') setStep('paste');
    return (
        <Dialog
            open={open}
            onClose={props.onClose}
            locked={busy}
            title="Paste a .env"
            description={
                step === 'paste'
                    ? 'Nothing is saved yet. You see what changes first.'
                    : 'Tick what to save. The values stay hidden here.'
            }
        >
            {/* Closed, the text is gone. */}
            {open && <Body {...props} step={step} setStep={setStep} busy={busy} setBusy={setBusy} />}
        </Dialog>
    );
}

const LIMITED = 'That was a lot of checks. Try again later.';

function Body({
    siteId,
    initial = '',
    live,
    healthPath,
    locked = false,
    remoteDatabase = false,
    php = false,
    firstCounts = false,
    onClose,
    step,
    setStep,
    busy,
    setBusy,
}: Omit<PasteEnvProps, 'open'> & {
    step: 'paste' | 'choose';
    setStep: (step: 'paste' | 'choose') => void;
    busy: boolean;
    setBusy: (busy: boolean) => void;
}) {
    const [text, setText] = useState(initial);
    const [error, setError] = useState<string>();
    const [compared, setCompared] = useState<Compared[]>([]);
    /** Which key of the site the comparison was about. Ticking the row of APP_KEY agrees to lose that one only. */
    const [revision, setRevision] = useState<string | null>(null);
    const [chosen, setChosen] = useState<ReadonlySet<string>>(new Set());
    const [restart, setRestart] = useState(live);
    const file = useMemo(() => readEnv(text, firstCounts), [text, firstCounts]);
    const area = useRef<HTMLTextAreaElement>(null);
    const count = file.entries.length;
    const moves = remoteDatabase && chosen.has('DATABASE_URL');
    const restarts = live && (moves || restart);
    const body = (entries: EnvEntry[]) => entries.map(({ key, value, expand }) => ({ key, value, expand }));

    async function compare() {
        const { keys, app_key_revision } = await panelJson<{ keys: Compared[]; app_key_revision?: string }>({
            method: 'post',
            url: `/sites/${siteId}/environment/import/preview`,
            data: { entries: body(file.entries) },
        });
        setCompared(keys);
        setRevision(app_key_revision ?? null);
        return keys;
    }

    /** The first deploy can bring the server's key while this dialog is open. The row then says what a change does. */
    async function askAboutKey() {
        setBusy(true);
        try {
            await compare();
            setChosen((before) => new Set([...before].filter((key) => key !== 'APP_KEY')));
            setError('This site has another APP_KEY by now. Tick APP_KEY again if yours is to replace it.');
        } catch {
            setError('This site has another APP_KEY by now. Go back and check the keys again.');
        } finally {
            setBusy(false);
        }
    }

    async function preview(event: FormEvent) {
        event.preventDefault();
        if (busy) return;
        if (count === 0 || count > MOST) {
            setError(count === 0 ? 'Paste lines like APP_NAME=Shop.' : `Save at most ${MOST} keys at once.`);
            area.current?.focus();
            return;
        }
        setBusy(true);
        setError(undefined);
        try {
            const keys = await compare();
            setChosen(new Set(keys.filter((entry) => entry.state !== 'same' && !entry.hold).map(({ key }) => key)));
            setStep('choose');
        } catch (failure) {
            const status = responseStatus(failure);
            setError(
                status === 429
                    ? LIMITED
                    : status === 422
                      ? 'Sokmo can’t save one of these keys. Check the text.'
                      : 'Couldn’t compare the keys. Try again.',
            );
        } finally {
            setBusy(false);
        }
    }

    function save() {
        let asks = false;
        router.post(
            `/sites/${siteId}/environment/import`,
            {
                entries: body(file.entries.filter(({ key }) => chosen.has(key))),
                restart: restarts,
                // Its row says what the app cannot read afterwards.
                replace_app_key: compared.some(({ key, hold }) => key === 'APP_KEY' && hold && chosen.has(key))
                    ? revision
                    : null,
            },
            {
                preserveScroll: true,
                onStart: () => {
                    setBusy(true);
                    setError(undefined);
                },
                onSuccess: onClose,
                onError: (errors) => {
                    asks = Boolean(errors.replace_app_key);
                    if (!asks) setError(Object.values(errors)[0] ?? 'Couldn’t save the keys.');
                },
                onHttpException: ({ status }) => {
                    if (status !== 429) return;
                    setError(LIMITED);
                    return false;
                },
                onFinish: () => {
                    if (asks) void askAboutKey();
                    else setBusy(false);
                },
            },
        );
    }

    const notes = [
        ...file.problems.map(({ line, key, message }) => ({
            id: `line-${line}`,
            text: `Line ${line}${key ? `, ${key}` : ''}: ${message}`,
        })),
        ...file.repeated.map(({ key, line }) => ({
            id: `twice-${key}`,
            text: `${key} is there more than once. Line ${line} counts.`,
        })),
        ...(file.empty.length > 0
            ? [
                  {
                      id: 'empty',
                      text: `Without a value: ${file.empty.slice(0, 6).join(', ')}${file.empty.length > 6 ? ` and ${file.empty.length - 6} more` : ''}.`,
                  },
              ]
            : []),
    ];
    const leftOut = notes.length > 0 && (
        <details className="group/plain rounded-md border border-line-muted bg-sunken px-3 py-2 text-xs text-fg-muted">
            <PlainSummary className="text-fg-2">{plural(notes.length, 'note')} about the text</PlainSummary>
            <ul className="mt-2 grid max-h-32 gap-1 overflow-y-auto [overflow-wrap:anywhere]">
                {notes.map(({ id, text }) => (
                    <li key={id}>{text}</li>
                ))}
            </ul>
        </details>
    );

    if (step === 'paste') {
        return (
            <form onSubmit={(event) => void preview(event)} className="flex flex-col gap-4" noValidate>
                <Field
                    label="Contents of the .env file"
                    hint="Comments, quotes, export and values of several lines are fine."
                    error={error}
                >
                    {({ id, describedBy, invalid }) => (
                        <TextArea
                            ref={area}
                            id={id}
                            data-autofocus
                            className="font-mono"
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            value={text}
                            onChange={(event) => {
                                setText(event.target.value);
                                setError(undefined);
                            }}
                            placeholder={'APP_NAME=Shop\nMAIL_MAILER=resend'}
                            autoComplete="off"
                            autoCapitalize="none"
                            autoCorrect="off"
                            spellCheck={false}
                            rows={10}
                        />
                    )}
                </Field>
                {leftOut}
                <ActionBar cancel={onClose} busy={busy}>
                    <Button type="submit" loading={busy} loadingText="Comparing">
                        {count > 0 ? `Check ${plural(count, 'key')}` : 'Check the keys'}
                    </Button>
                </ActionBar>
            </form>
        );
    }

    const groups = [
        { state: 'new', title: 'New' },
        { state: 'changed', title: 'Changed' },
    ] as const;
    const same = compared.filter((entry) => entry.state === 'same');
    return (
        <div className="flex flex-col gap-4">
            <div className="flex max-h-[min(24rem,50dvh)] flex-col gap-4 overflow-y-auto overscroll-contain">
                {groups.map(({ state, title }) => {
                    const entries = compared.filter((entry) => entry.state === state);
                    return (
                        entries.length > 0 && (
                            <KeyGroup
                                key={state}
                                title={title}
                                entries={entries}
                                chosen={chosen}
                                disabled={busy}
                                onChange={setChosen}
                            />
                        )
                    );
                })}
                {same.length > 0 && (
                    <p className="text-xs text-fg-muted [overflow-wrap:anywhere]">
                        <span className="font-medium text-fg-2">{same.length} the same: </span>
                        {same.map(({ key }) => key).join(', ')}
                    </p>
                )}
            </div>
            {leftOut}
            {moves && <MovesDatabase live={live} healthPath={healthPath} php={php} />}
            {live && !moves && chosen.size > 0 && (
                <CheckboxCard
                    label="Restart after saving"
                    description={`One restart for all of them, then a check of ${healthPath}. Requests may briefly fail.`}
                    checked={restart}
                    onCheckedChange={setRestart}
                    disabled={busy}
                    className="text-ui"
                />
            )}
            <FormAlert messages={[error]} />
            <ActionBar>
                <Button variant="default" disabled={busy} onClick={() => setStep('paste')}>
                    Back
                </Button>
                {same.length === compared.length ? (
                    <Button onClick={onClose}>Nothing to save</Button>
                ) : (
                    <Button disabled={chosen.size === 0 || locked} loading={busy} loadingText="Saving" onClick={save}>
                        {`Save ${plural(chosen.size, 'key')}${restarts ? ' and restart' : ''}`}
                    </Button>
                )}
            </ActionBar>
        </div>
    );
}

function KeyGroup({
    title,
    entries,
    chosen,
    disabled,
    onChange,
}: {
    title: string;
    entries: Compared[];
    chosen: ReadonlySet<string>;
    disabled: boolean;
    onChange: (chosen: ReadonlySet<string>) => void;
}) {
    const id = useId();
    // A key that Sokmo held back is ticked only by its own box.
    const free = entries.filter(({ hold }) => !hold);
    const ticked = free.filter(({ key }) => chosen.has(key)).length;
    const set = (keys: string[], on: boolean) => {
        const next = new Set(chosen);
        for (const key of keys) {
            if (on) next.add(key);
            else next.delete(key);
        }
        onChange(next);
    };
    const Title = free.length > 0 ? 'label' : 'div';
    return (
        <section aria-labelledby={id}>
            <Title
                className={cn(
                    'flex min-h-8 items-center gap-2.5 px-3 text-ui font-medium text-fg pointer-coarse:min-h-11',
                    free.length > 0 && 'cursor-pointer',
                )}
            >
                {free.length > 0 && (
                    <Checkbox
                        checked={ticked === free.length}
                        indeterminate={ticked > 0 && ticked < free.length}
                        disabled={disabled}
                        onCheckedChange={(on) =>
                            set(
                                free.map(({ key }) => key),
                                on,
                            )
                        }
                    />
                )}
                <span id={id}>
                    {title} <span className="font-normal text-fg-muted">{entries.length}</span>
                </span>
            </Title>
            <ul className="divide-y divide-line-muted rounded-lg border border-line">
                {entries.map(({ key, hold }) => (
                    <li key={key}>
                        <label
                            className={cn(
                                'flex min-h-9 cursor-pointer items-start gap-2.5 px-3 py-2 transition-colors duration-100 hover:bg-hover pointer-coarse:min-h-11',
                                disabled && 'cursor-not-allowed',
                            )}
                        >
                            <Checkbox
                                className="mt-0.5"
                                checked={chosen.has(key)}
                                disabled={disabled}
                                onCheckedChange={(on) => set([key], on)}
                            />
                            <span className="min-w-0">
                                <span className="block font-mono text-[12.5px] text-fg [overflow-wrap:anywhere]">
                                    {key}
                                </span>
                                {hold && <span className="block text-xs text-fg-muted">{hold}</span>}
                            </span>
                        </label>
                    </li>
                ))}
            </ul>
        </section>
    );
}
