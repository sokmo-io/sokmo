import { Tip } from '@/components/Tip';
import { ActionBar } from '@/components/ActionBar';
import { MovesDatabase, PasteEnv } from '@/components/PasteEnv';
import { AttachStorage } from '@/components/AttachStorage';
import { BrowserMark, NextBuild } from '@/components/BrowserValues';
import { usePermissions } from '@/hooks/usePermissions';
import { HttpCancelledError } from '@inertiajs/core';
import { http, router, useForm } from '@inertiajs/react';
import { useEffect, useRef, useState, type ClipboardEvent, type FormEvent } from 'react';

import { ChevronRight, Eye, Lock, Plus } from '@/components/icons';
import { Cell, columnsFrom, DataTable, Row, type Column } from '@/components/DataTable';
import { Dialog } from '@/components/Dialog';
import { notify } from '@/components/Toast';
import { cn } from '@/lib/cn';
import { currentQuestion } from '@/lib/confirmIdentity';
import type { EnvKey, LeftOut } from '@/types/models';
import { ConfirmButton, CopyButton } from '@/components/Actions';
import { CheckboxCard } from '@/components/Checkbox';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { Field, TextArea, TextInput } from '@/components/Field';
import { Banner, FormAlert } from '@/components/FormAlert';
import { HowThisWorks } from '@/components/PhoneRows';
import { plural } from '@/lib/format';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { useRoomy } from '@/hooks/useWide';
import { useTableSort } from '@/hooks/useTableSort';
import { sortRows } from '@/lib/sort';
import { looksLikeEnv } from '@/lib/env';
import { defaultType } from '@/lib/envSecrets';
import { checkEnvKey, compact } from '@/lib/validate';
import type { SiteEnvironmentPageProps } from '@/types/pages';

type KeyType = EnvKey['type'];

const columns: Array<Column<EnvKey>> = [
    { key: 'key', label: 'Key', width: 'minmax(0, 1fr)', value: (entry) => entry.key },
    { key: 'type', label: 'Type', width: '5rem', value: (entry) => entry.type },
    { key: 'value', label: 'Value', width: 'minmax(0, 1.4fr)' },
    { key: 'actions', label: 'Actions', width: '5.5rem', quiet: true },
];

interface EnvironmentRowProps {
    siteId: string;
    entry: EnvKey;
    /** The value of a setting that needs no hiding. */
    plain?: string;
    canManage: boolean;
    /** The server of the site makes its JavaScript, with these values. */
    builtHere: boolean;
    /** Why its builds do not take this one. */
    leftOut?: LeftOut;
    onEdit: () => void;
}

function EnvironmentRow({ siteId, entry, plain, canManage, builtHere, leftOut, onEdit }: EnvironmentRowProps) {
    const [revealed, setValue] = useState<string | null>(null);
    const [pending, setPending] = useState(false);
    const [animate, setAnimate] = useState(false);
    const request = useRef<AbortController | null>(null);
    const secret = entry.type !== 'config';
    const value = plain ?? revealed;
    const shown = value !== null;

    function hide() {
        request.current?.abort();
        request.current = null;
        setPending(false);
        setValue(null);
    }

    useEffect(() => {
        if (plain !== undefined || (!shown && !pending)) return;
        function onVisibility() {
            // Fetching a code from another app hides the page, and must not call off the question.
            if (document.hidden && !currentQuestion()) hide();
        }
        document.addEventListener('visibilitychange', onVisibility);
        window.addEventListener('pagehide', hide);
        const timer = shown ? window.setTimeout(hide, 30_000) : undefined;
        return () => {
            document.removeEventListener('visibilitychange', onVisibility);
            window.removeEventListener('pagehide', hide);
            window.clearTimeout(timer);
        };
    }, [pending, plain, shown]);

    useEffect(() => () => request.current?.abort(), []);

    async function toggle(pointer: boolean) {
        setAnimate(pointer);
        if (shown || request.current) {
            hide();
            return;
        }
        const controller = new AbortController();
        request.current = controller;
        setPending(true);
        try {
            const response = await http.getClient().request({
                method: 'post',
                url: `/sites/${siteId}/environment/reveal`,
                headers: { Accept: 'application/json' },
                data: { key: entry.key },
                signal: controller.signal,
            });
            if (controller.signal.aborted || document.hidden) return;
            const data: unknown = JSON.parse(response.data);
            if (!data || typeof data !== 'object' || !('value' in data) || typeof data.value !== 'string') {
                throw new Error('Invalid reveal response');
            }
            setValue(data.value);
        } catch (error) {
            if (!controller.signal.aborted && !(error instanceof HttpCancelledError))
                notify('error', `Couldn’t show ${entry.key}. Try again later.`);
        } finally {
            if (request.current === controller) {
                request.current = null;
                setPending(false);
            }
        }
    }

    const fade = animate ? 'motion-safe:transition-[opacity,filter] motion-safe:duration-150 motion-safe:ease-out' : '';
    return (
        <Row
            className={cn(
                'min-h-12 items-center py-2.5 transition-colors duration-100 hover:bg-hover',
                '@max-[36rem]:grid @max-[36rem]:grid-cols-[auto_minmax(0,1fr)_auto] @max-[36rem]:gap-x-1.5 @max-[36rem]:gap-y-0.5',
                columnsFrom['36rem'],
            )}
        >
            <Cell
                head
                className="font-mono text-[12.5px] font-medium text-fg [overflow-wrap:anywhere] @max-[36rem]:col-span-2"
            >
                {canManage && (
                    // The whole row opens the editor; the eye and copy buttons sit above it.
                    <button
                        type="button"
                        className="tap-compact absolute inset-0 z-0 cursor-pointer rounded-none focus-inset"
                        aria-label={`Change ${entry.key}`}
                        onClick={onEdit}
                    />
                )}
                {entry.key}
                <BrowserMark entry={entry} builtHere={builtHere} leftOut={leftOut} />
            </Cell>
            <Cell className="flex @max-[36rem]:row-start-2 @max-[36rem]:self-start">
                <span
                    title={secret ? 'Secret: can be replaced, not read' : undefined}
                    className="mt-0.5 inline-flex shrink-0 items-center gap-0.5 rounded border border-line bg-subtle px-1 text-[10px] font-medium text-fg-muted"
                >
                    {secret && <Lock size={12} />}
                    {secret ? 'Secret' : 'Config'}
                    {secret && <span className="sr-only">: can be replaced, not read</span>}
                </span>
            </Cell>
            <Cell
                className={cn(
                    'relative min-h-5 font-mono text-[11px] leading-5 @max-[36rem]:row-start-2',
                    // Hidden, the dots let a tap through to the row.
                    !shown && 'pointer-events-none',
                )}
            >
                <span
                    aria-hidden={shown}
                    className={cn(
                        'absolute inset-0 overflow-hidden text-fg-subtle select-none',
                        fade,
                        shown && 'opacity-0 blur-[2px]',
                    )}
                >
                    <span className="sr-only">Value hidden: </span>••••••••
                </span>
                <span
                    className={cn(
                        // Shown, the value wraps in full (long URLs included); hidden, it takes no room.
                        'text-fg select-text',
                        fade,
                        shown
                            ? 'relative block break-all whitespace-pre-wrap'
                            : 'pointer-events-none absolute inset-0 overflow-hidden whitespace-pre opacity-0 blur-[2px]',
                    )}
                >
                    {value === '' ? <span className="text-fg-muted">empty</span> : value}
                </span>
            </Cell>
            <Cell className="flex items-center justify-end gap-1 @max-[36rem]:col-start-3 @max-[36rem]:row-span-2 @max-[36rem]:row-start-1">
                {canManage && !secret && (
                    <span className="relative flex shrink-0 items-center gap-1">
                        <span className="w-7">
                            {shown && (
                                <Tip text="Copy value">
                                    <CopyButton
                                        value={value}
                                        variant="invisible"
                                        label={`Copy value of ${entry.key}`}
                                        className="tap-compact w-7 gap-0 px-0 pointer-coarse:h-8! [&_.grid]:sr-only"
                                    />
                                </Tip>
                            )}
                        </span>
                        {plain === undefined && (
                            <Tip text={shown ? 'Hide value' : 'Show value'}>
                                <Button
                                    variant="invisible"
                                    size="sm"
                                    className="tap-compact w-7 px-0 pointer-coarse:h-8!"
                                    aria-label={`${shown ? 'Hide' : 'Show'} value of ${entry.key}`}
                                    aria-busy={pending}
                                    onClick={(event) => void toggle(event.detail > 0)}
                                >
                                    <span className="relative block">
                                        <Eye size={16} />
                                        {shown && (
                                            <span className="absolute top-1/2 left-0 h-px w-full rotate-45 bg-current" />
                                        )}
                                    </span>
                                </Button>
                            </Tip>
                        )}
                    </span>
                )}
                {canManage && (
                    <ChevronRight
                        size={14}
                        aria-hidden="true"
                        className="pointer-events-none ml-1 shrink-0 text-fg-subtle"
                    />
                )}
            </Cell>
        </Row>
    );
}

interface EnvForm {
    type: KeyType | null;
    key: string;
    value: string;
}

function check(data: EnvForm, canKeep: boolean) {
    return compact<keyof EnvForm>({
        key: checkEnvKey(data.key),
        value: !canKeep && !data.value.trim() ? 'Enter a value. To delete the key, use Remove in the list.' : undefined,
    });
}

/** What a link asks for, taken out of the address. */
function takeWish(name: 'key' | 'paste'): string | null {
    const url = new URL(window.location.href);
    const wish = url.searchParams.get(name);
    if (wish === null) return null;
    url.searchParams.delete(name);
    window.history.replaceState(window.history.state, '', `${url.pathname}${url.search}${url.hash}`);
    return wish;
}

function dropWishes() {
    takeWish('key');
    takeWish('paste');
}

/** The keys that say which database an app uses. Only Laravel PHP reads the parts. */
const DATABASE_KEYS = ['DB_URL', 'DB_CONNECTION', 'DB_HOST', 'DB_PORT', 'DB_DATABASE'];

/** The server would not get what somebody saves now. */
const takesNoValue = (site: SiteEnvironmentPageProps['site']) =>
    Boolean(site.environment_claimed || site.removing || site.finish_removal) ||
    site.status === 'deploying' ||
    site.setup_status === 'running' ||
    site.setup_status === 'unknown';

/** The Environment tab of a site: the keys, the editor sheet and a restart. */
export function EnvironmentPanel({
    site,
    keys,
    plain,
    can_manage,
    remoteDatabase,
    backedUp = false,
    storage = [],
    nextBuild = [],
    leftOut,
}: SiteEnvironmentPageProps) {
    const canManage = can_manage === true;
    const { deploy } = usePermissions();
    const roomy = useRoomy();
    const form = useForm<EnvForm>({ key: '', value: '', type: null });
    const [sorting, setSorting] = useTableSort('sokmo:environment-sort', columns);
    const existing = keys.find((entry) => entry.key === form.data.key);
    const exists = Boolean(existing);
    const managedUrl = remoteDatabase && form.data.key === 'DATABASE_URL';
    const leadsToDatabase =
        form.data.key === 'DATABASE_URL' || (site.runtime === 'php' && DATABASE_KEYS.includes(form.data.key));
    const type = managedUrl
        ? 'secret'
        : (form.data.type ?? existing?.type ?? defaultType(form.data.key, form.data.value));
    const canKeep = existing?.type === 'config' && type === 'secret';
    const formRef = useRef<HTMLFormElement>(null);
    const keyRef = useRef<HTMLInputElement>(null);
    const valueRef = useRef<HTMLTextAreaElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const [editing, setEditing] = useState<false | 'add' | 'edit'>(false);
    /** The site has another APP_KEY, so the same dialog asks before that one goes. The answer names the key it is about. */
    const [replacing, setReplacing] = useState<string | null>(null);
    /** The site got one more key while the question was open. */
    const [keyMoved, setKeyMoved] = useState(false);
    const [keeping, setKeeping] = useState(false);
    const [removing, setRemoving] = useState<string | null>(null);
    /** The text to start with, while the dialog for a whole .env is open. */
    const [pasting, setPasting] = useState<string | null>(null);
    const [showing, setShowing] = useState(false);
    const hidden = plain?.hidden ?? [];
    const [removeError, setRemoveError] = useState<string | null>(null);
    const [restarting, setRestarting] = useState(false);
    const [restartError, setRestartError] = useState<string | null>(null);
    const live = (site.setup_status ?? 'ok') === 'ok' && Boolean(site.release_sha);
    const [restartOnSave, setRestartOnSave] = useState(live);
    // The app has to answer with the new address before the old login ends.
    const restarts = live && (managedUrl || restartOnSave);
    const metadataOnly = canKeep && !form.data.value.trim();
    const pending = site.environment_status === 'pending';
    const locked = takesNoValue(site);
    const failed = site.environment_status === 'failed';
    const saved = site.environment_status === 'saved';
    const healthPath = site.health_path ?? '/up';

    function restart() {
        router.post(
            `/sites/${site.id}/environment/apply`,
            {},
            {
                preserveScroll: true,
                onStart: () => {
                    setRestarting(true);
                    setRestartError(null);
                },
                onError: (errors) =>
                    setRestartError(errors.key ?? Object.values(errors)[0] ?? 'Couldn’t restart the app.'),
                onFinish: () => setRestarting(false),
            },
        );
    }

    function keepKey() {
        router.post(
            `/sites/${site.id}/app-key/keep`,
            {},
            {
                preserveScroll: true,
                onStart: () => setKeeping(true),
                onError: () => notify('error', 'Couldn’t save that. Try again.'),
                onFinish: () => setKeeping(false),
            },
        );
    }

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        const problems = check(form.data, canKeep);
        if (Object.keys(problems).length > 0) {
            form.clearErrors();
            form.setError(problems as Record<keyof EnvForm, string>);
            focusError();
            return;
        }
        form.transform((data) => ({
            ...data,
            type,
            restart: restarts && !metadataOnly,
            replace_app_key: replacing,
        }));
        form.post(`/sites/${site.id}/environment`, {
            preserveScroll: true,
            onSuccess: () => {
                form.reset();
                setEditing(false);
                setReplacing(null);
            },
            onError: (errors: Partial<Record<string, string>>) => {
                const revision = errors.app_key_revision ?? null;
                setKeyMoved(replacing !== null && revision !== null);
                setReplacing(revision);
                if (revision === null) focusError();
            },
        });
    }

    /** Opens the editor: a bottom sheet on phones, a dialog on wider screens. */
    function edit(key: string) {
        form.clearErrors();
        setRemoveError(null);
        setRestartOnSave(live);
        setReplacing(null);
        form.setData({ key, value: '', type: null });
        setEditing(keys.some((entry) => entry.key === key) ? 'edit' : 'add');
    }

    // After the dialog opened: with a name, only the value is missing. A question starts at the way back.
    useEffect(() => {
        if (replacing) formRef.current?.querySelector<HTMLElement>('[data-back]')?.focus();
        else if (editing) (form.data.key ? valueRef : keyRef).current?.focus();
    }, [editing, replacing]);

    // Other pages hand over here: `?key=<name>` opens the editor and `?paste=1` the dialog for a whole .env.
    useEffect(() => {
        const key = takeWish('key')?.toUpperCase();
        if (takeWish('paste') && canManage) setPasting('');
        else if (key && canManage && !checkEnvKey(key)) edit(key);
        // After a first load Inertia writes the address again as it was.
        return router.on('navigate', dropWishes);
    }, []);

    function closeEditor() {
        if (form.processing) return;
        setEditing(false);
        setReplacing(null);
        form.reset();
        form.clearErrors();
    }

    /** Several lines of a .env in a field for one key belong in the other dialog. */
    function pasted(event: ClipboardEvent<HTMLElement>) {
        const text = event.clipboardData.getData('text');
        if (editing !== 'add' || !looksLikeEnv(text)) return;
        event.preventDefault();
        closeEditor();
        setPasting(text);
    }

    function showSettings() {
        router.post(
            `/sites/${site.id}/environment/settings`,
            { keys: hidden },
            {
                preserveScroll: true,
                onStart: () => setShowing(true),
                onError: (errors) => notify('error', Object.values(errors)[0] ?? 'Couldn’t show these settings.'),
                onFinish: () => setShowing(false),
            },
        );
    }

    function remove(key: string) {
        router.post(
            `/sites/${site.id}/environment`,
            { key, remove: 1, restart: restarts },
            {
                preserveScroll: true,
                onStart: () => {
                    setRemoving(key);
                    setRemoveError(null);
                },
                onSuccess: () => {
                    setEditing(false);
                    form.reset();
                },
                onError: (errors) => setRemoveError(errors.key ?? errors.remove ?? `Couldn’t remove ${key}.`),
                onFinish: () => setRemoving(null),
            },
        );
    }

    const attachStorage = (
        <AttachStorage
            siteId={site.id}
            connections={storage}
            existing={keys.map((entry) => entry.key)}
            live={live}
            healthPath={healthPath}
            disabled={locked}
            row={!roomy && keys.length > 0}
        />
    );
    const explains = (
        <p className="prose-width text-[12.5px] text-fg-muted">
            Config values can be shown, and each look goes in the Diary, except for plain settings like APP_ENV. Secret
            values are never shown again. The app reads changes when it restarts.
            {canManage && (
                <span className="touch-only">
                    {' '}
                    Tap the eye to show or hide a Config value. The copy button appears while the value is visible.
                </span>
            )}
        </p>
    );
    const inventory = (
        <section
            aria-labelledby={keys.length > 0 ? 'keys-title' : undefined}
            aria-label={keys.length === 0 ? 'Keys' : undefined}
            className="flex min-w-0 flex-col gap-3"
        >
            <FormAlert messages={[removeError]} />
            {keys.length === 0 ? (
                <EmptyState
                    art="environment"
                    title="No keys yet"
                    guide={canManage && 'environment'}
                    action={
                        canManage && (
                            <>
                                <EmptyStateAction aria-haspopup="dialog" onClick={() => setPasting('')}>
                                    Paste a .env
                                </EmptyStateAction>
                                <EmptyStateAction onClick={() => edit('')}>Add a key</EmptyStateAction>
                                {attachStorage}
                            </>
                        )
                    }
                >
                    {canManage
                        ? 'Add keys like DATABASE_URL to the .env file shared by every release.'
                        : 'An owner or admin can add environment keys for this site.'}
                </EmptyState>
            ) : (
                <Card>
                    <CardHeader
                        id="keys-title"
                        title={plural(keys.length, 'key')}
                        icon="env"
                        actions={
                            canManage && (
                                <>
                                    {roomy && attachStorage}
                                    <Button
                                        size="sm"
                                        variant="default"
                                        aria-haspopup="dialog"
                                        className="tap-compact pointer-coarse:h-8!"
                                        onClick={() => setPasting('')}
                                        disabled={locked}
                                    >
                                        Paste a .env
                                    </Button>
                                    <Button
                                        size="sm"
                                        icon={Plus}
                                        className="tap-compact pointer-coarse:h-8!"
                                        onClick={() => edit('')}
                                    >
                                        Add
                                    </Button>
                                </>
                            )
                        }
                    />
                    <DataTable
                        labelledBy="keys-title"
                        columns={columns}
                        stack="36rem"
                        sorting={sorting}
                        onSort={setSorting}
                        order="the order in .env"
                    >
                        {sortRows(keys, columns, sorting).map((entry) => (
                            <EnvironmentRow
                                key={`${site.id}:${entry.key}:${entry.type}:${canManage}`}
                                siteId={site.id}
                                entry={entry}
                                plain={plain?.values[entry.key]}
                                canManage={canManage}
                                builtHere={Boolean(site.builds_frontend)}
                                leftOut={leftOut?.[entry.key]}
                                onEdit={() => edit(entry.key)}
                            />
                        ))}
                    </DataTable>
                    {canManage && !roomy && <div className="border-t border-line">{attachStorage}</div>}
                    {canManage && hidden.length > 0 && (
                        <div className="flex flex-wrap items-center gap-x-4 gap-y-2 border-t border-line px-4 py-3 text-xs text-fg-muted">
                            <p className="min-w-0 flex-[1_1_16rem]">
                                {plural(hidden.length, 'plain setting')} {hidden.length === 1 ? 'is' : 'are'} marked
                                Secret, so nobody can read {hidden.length === 1 ? 'it' : 'them'} here.
                            </p>
                            <ConfirmButton
                                size="sm"
                                className="ml-auto"
                                question={hidden.length === 1 ? 'Show this setting?' : 'Show these settings?'}
                                description={
                                    <>
                                        <span className="font-mono [overflow-wrap:anywhere]">{hidden.join(', ')}</span>
                                        <span className="mt-2 block">
                                            They become Config: owners and admins see the values here, and so can the AI
                                            clients they connect. Nothing changes on the server. Every other Secret
                                            stays hidden.
                                        </span>
                                    </>
                                }
                                confirmLabel="Show them"
                                confirmVariant="primary"
                                busyLabel="Saving"
                                onConfirm={showSettings}
                                busy={showing}
                            >
                                Show them
                            </ConfirmButton>
                        </div>
                    )}
                </Card>
            )}
        </section>
    );
    return (
        <>
            <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
                {roomy ? explains : <HowThisWorks>{explains}</HowThisWorks>}
                {(canManage || deploy) && live && !pending && !failed && !saved && (
                    <ConfirmButton
                        icon="settings"
                        question={`Restart ${site.name}?`}
                        description={`Sokmo writes the saved .env, restarts the web service, workers and scheduler for ${site.domain}, then checks ${healthPath}. Requests may briefly fail.`}
                        confirmLabel="Restart the app"
                        busyLabel="Restarting"
                        onConfirm={restart}
                        busy={restarting}
                        disabled={locked}
                    >
                        Restart the app
                    </ConfirmButton>
                )}
            </div>

            <FormAlert title="Couldn’t queue the update" messages={[restartError]} />
            {pending && (
                <Banner
                    role="status"
                    title={site.environment_claimed ? 'Updating environment…' : 'Environment update queued'}
                >
                    {site.environment_restart
                        ? `Writing .env, restarting the web service, workers and scheduler, then checking ${healthPath}.`
                        : 'Writing .env without restarting the site.'}
                </Banner>
            )}
            {site.environment_status === 'applied' && (
                <Banner role="status" tone="success" title="Environment applied">
                    Restarted the site. {healthPath} returned HTTP 200.
                </Banner>
            )}
            {saved && (
                <Banner
                    role="status"
                    tone={live ? 'warning' : 'info'}
                    title={live ? 'Restart the site to use the new environment' : 'Environment saved'}
                    actions={
                        live &&
                        (canManage || deploy) && (
                            <Tip text={`Restart the web service, workers and scheduler, then check ${healthPath}`}>
                                <Button size="sm" onClick={restart} disabled={locked} loading={restarting}>
                                    Restart to apply
                                </Button>
                            </Tip>
                        )
                    }
                >
                    {live
                        ? 'The running site still uses its previous settings.'
                        : 'The next deploy will use these settings.'}
                </Banner>
            )}
            {failed && (
                <Banner
                    role="alert"
                    tone="danger"
                    title="Environment update failed"
                    actions={
                        canManage && (
                            <Tip
                                text={
                                    site.environment_restart
                                        ? 'Write .env and restart again'
                                        : 'Write .env again without restarting'
                                }
                            >
                                <Button size="sm" onClick={restart} disabled={locked} loading={restarting}>
                                    Retry
                                </Button>
                            </Tip>
                        )
                    }
                >
                    {site.environment_error}
                </Banner>
            )}

            {site.app_key_kept && (
                <Banner
                    role="status"
                    tone="warning"
                    title="The server has another APP_KEY"
                    actions={
                        canManage && (
                            <>
                                <Button
                                    size="sm"
                                    variant="default"
                                    onClick={() => edit('APP_KEY')}
                                    disabled={locked || pending || keeping}
                                >
                                    Replace it
                                </Button>
                                <Button size="sm" variant="default" onClick={keepKey} loading={keeping}>
                                    Keep it
                                </Button>
                            </>
                        )
                    }
                >
                    Sokmo kept that key and left out the one that was saved here. The app may need the server’s key to
                    read what it encrypted.
                </Banner>
            )}

            {!canManage && (
                <Banner tone="info" title="Read only">
                    Only owners and admins of this team can add, change or remove keys.
                </Banner>
            )}

            <NextBuild site={site} keys={keys} changed={nextBuild} leftOut={leftOut} canDeploy={canManage} />

            {inventory}

            {canManage && (
                <PasteEnv
                    siteId={site.id}
                    open={pasting !== null}
                    initial={pasting ?? ''}
                    live={live}
                    healthPath={healthPath}
                    locked={locked}
                    remoteDatabase={remoteDatabase}
                    php={site.runtime === 'php'}
                    firstCounts={site.runtime === 'rust'}
                    onClose={() => setPasting(null)}
                />
            )}
            {canManage && (
                <Dialog
                    open={editing !== false}
                    onClose={closeEditor}
                    locked={form.processing || removing !== null}
                    title={
                        replacing ? (
                            'Replace APP_KEY?'
                        ) : editing === 'edit' ? (
                            <span className="font-mono">{form.data.key}</span>
                        ) : (
                            'Add a key'
                        )
                    }
                    description={
                        replacing
                            ? `${site.domain} has another key already.`
                            : editing === 'edit'
                              ? existing?.type === 'secret'
                                  ? 'Secret: enter a new value to replace it.'
                                  : 'Config: enter a new value to replace it.'
                              : 'Encrypted at rest. The app reads it at its next restart or deploy.'
                    }
                >
                    <form ref={formRef} onSubmit={submit} className="flex flex-col gap-5" noValidate>
                        {replacing !== null && (
                            <>
                                {keyMoved && (
                                    <FormAlert
                                        messages={['The key of this site changed meanwhile. Nothing was saved.']}
                                    />
                                )}
                                <div className="flex flex-col gap-3 text-ui text-fg-2">
                                    <p>With another key, the app can’t read what it encrypted before:</p>
                                    <ul className="list-disc space-y-1.5 pl-5">
                                        <li>Encrypted values in the database, such as saved tokens</li>
                                        <li>Sessions and cookies, so everybody has to sign in again</li>
                                    </ul>
                                    <p>
                                        Replace it when the site or its database came from somewhere else and you
                                        entered the key from there. Sokmo can’t bring the old key back.
                                    </p>
                                </div>
                                <ActionBar>
                                    <Button
                                        variant="default"
                                        data-back
                                        disabled={form.processing}
                                        onClick={() => {
                                            form.clearErrors();
                                            setReplacing(null);
                                        }}
                                    >
                                        Back
                                    </Button>
                                    <Button
                                        type="submit"
                                        variant="danger"
                                        disabled={locked}
                                        loading={form.processing}
                                        loadingText="Saving"
                                    >
                                        {restarts ? 'Replace and restart' : 'Replace the key'}
                                    </Button>
                                </ActionBar>
                            </>
                        )}
                        <div className={cn('flex flex-col gap-4', replacing !== null && 'hidden')}>
                            {editing !== 'edit' && (
                                <Field
                                    label="Key"
                                    hint="Capital letters, digits and underscores."
                                    error={form.errors.key}
                                >
                                    {({ id, describedBy, invalid }) => (
                                        <TextInput
                                            ref={keyRef}
                                            id={id}
                                            mono
                                            aria-describedby={describedBy}
                                            aria-invalid={invalid}
                                            value={form.data.key}
                                            onPaste={pasted}
                                            onChange={(event) =>
                                                form.setData({
                                                    ...form.data,
                                                    key: event.target.value.toUpperCase(),
                                                    type: null,
                                                })
                                            }
                                            placeholder="ORDER_EXPORT_BUCKET"
                                            autoComplete="off"
                                            autoCapitalize="characters"
                                            spellCheck={false}
                                            required
                                        />
                                    )}
                                </Field>
                            )}
                            {managedUrl && (
                                <MovesDatabase live={live} healthPath={healthPath} php={site.runtime === 'php'} />
                            )}
                            {backedUp && leadsToDatabase && (
                                <p className="text-ui text-fg-2">
                                    Sokmo backs up only the database that it made for this site. If the app uses another
                                    one, make your own copies of that.
                                </p>
                            )}
                            <fieldset className="flex flex-col gap-1.5">
                                <legend className="mb-1.5 text-[12.5px] font-medium text-fg">Type</legend>
                                <div className="inline-flex self-start rounded-lg border border-line bg-subtle p-0.5">
                                    {(['config', 'secret'] as const).map((option) => (
                                        <label
                                            key={option}
                                            className="ui-press tap-compact flex h-7 cursor-pointer items-center gap-1 rounded-md px-3 text-[12px] font-medium text-fg-muted has-checked:bg-panel has-checked:text-fg has-checked:shadow-sm has-focus-visible:outline-2 has-focus-visible:outline-accent"
                                        >
                                            <input
                                                className="sr-only"
                                                type="radio"
                                                name="type"
                                                value={option}
                                                disabled={managedUrl && option === 'config'}
                                                checked={type === option}
                                                onChange={() => form.setData('type', option)}
                                            />
                                            {option === 'secret' && <Lock size={12} />}
                                            <span className="trim-text">
                                                {option === 'config' ? 'Config' : 'Secret'}
                                            </span>
                                        </label>
                                    ))}
                                </div>
                            </fieldset>
                            <Field
                                label="Value"
                                hint={
                                    canKeep
                                        ? 'Leave blank to keep the value and make it Secret.'
                                        : existing?.type === 'secret'
                                          ? 'Enter a new value. The current Secret cannot be read.'
                                          : exists
                                            ? 'This replaces the current value.'
                                            : undefined
                                }
                                error={form.errors.value}
                            >
                                {({ id, describedBy, invalid }) => (
                                    <TextArea
                                        ref={valueRef}
                                        id={id}
                                        aria-describedby={describedBy}
                                        aria-invalid={invalid}
                                        value={form.data.value}
                                        onPaste={pasted}
                                        onChange={(event) => form.setData('value', event.target.value)}
                                        autoComplete="off"
                                        spellCheck={false}
                                        required={!canKeep}
                                        rows={3}
                                    />
                                )}
                            </Field>
                            {live && !managedUrl && (
                                <CheckboxCard
                                    label="Restart after saving"
                                    description={`Restart the web service, workers and scheduler, then check ${healthPath} once. Requests may briefly fail.`}
                                    checked={restartOnSave}
                                    onCheckedChange={setRestartOnSave}
                                    disabled={form.processing || locked}
                                />
                            )}
                            <FormAlert messages={[editing === 'edit' ? form.errors.key : null, removeError]} />
                        </div>
                        <div className={cn('flex flex-wrap items-center gap-2', replacing !== null && 'hidden')}>
                            {editing === 'edit' && (
                                <ConfirmButton
                                    question={`Remove ${form.data.key}?`}
                                    description={
                                        <>
                                            Sokmo deletes it from {site.domain}&apos;s shared .env.{' '}
                                            {restarts
                                                ? 'The site will restart immediately.'
                                                : 'The change takes effect on the next restart or deploy.'}{' '}
                                            If the app needs this key, its health check may fail.
                                        </>
                                    }
                                    confirmLabel={restarts ? 'Remove and restart' : 'Remove key'}
                                    disabled={locked || form.processing}
                                    busyLabel="Removing"
                                    dialogIcon="env"
                                    variant="invisible"
                                    className="mr-auto text-danger-fg! hover:bg-danger-muted!"
                                    onConfirm={() => remove(form.data.key)}
                                    busy={removing === form.data.key}
                                    srLabel={form.data.key}
                                >
                                    Remove
                                </ConfirmButton>
                            )}
                            <ActionBar cancel={closeEditor} busy={form.processing}>
                                <Button
                                    type="submit"
                                    variant="primary"
                                    disabled={locked || removing !== null}
                                    loading={form.processing}
                                    loadingText="Saving"
                                >
                                    {metadataOnly ? 'Make secret' : restarts ? 'Save and restart' : 'Save'}
                                </Button>
                            </ActionBar>
                        </div>
                    </form>
                </Dialog>
            )}
        </>
    );
}
