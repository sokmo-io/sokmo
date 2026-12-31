import { tile } from '@/components/Tile';
import { HttpCancelledError, HttpResponseError } from '@inertiajs/core';
import { http, router, usePage } from '@inertiajs/react';
import { useEffect, useRef, useState, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { CopyButton } from '@/components/Actions';
import { CommandText } from '@/components/CommandBox';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { ChoiceBadge } from '@/components/ChoiceBadge';
import { Dialog } from '@/components/Dialog';
import { EmptyState } from '@/components/EmptyState';
import { Choice, Field, TextInput } from '@/components/Field';
import { Banner } from '@/components/FormAlert';
import { Eye, Key, Pencil, Refresh, Trash } from '@/components/icons';
import { SettingRow, SheetActions } from '@/components/PhoneRows';
import { Cut, Line, Side } from '@/components/RemovalPicture';
import { Skeleton } from '@/components/Skeleton';
import { visitToast } from '@/components/Toast';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import type { SetupStatus } from '@/types/models';
import type { AppLogin, DatabaseLogin, DatabaseLogins, SiteShowPageProps } from '@/types/pages';

import { LoginRows, useHideWhenIdle } from './AppLogin';

type Access = DatabaseLogin['access'];

const may: Record<Access, { word: string; about: string; icon: typeof Eye }> = {
    read: {
        word: 'Read only',
        about: 'Looks at the data and changes nothing. Right for reports and support.',
        icon: Eye,
    },
    write: {
        word: 'Read and write',
        about: 'Can also add, change and delete rows. The tables themselves stay as they are.',
        icon: Pencil,
    },
};

/** Logins for people and tools, each with a name of its own, beside the one of the app. */
export function Logins({
    siteId,
    tunnel,
    elsewhere,
    canManage,
}: {
    siteId: string;
    tunnel?: string | null;
    /** The app does not use the address of this database, so there is no tunnel for a new login. */
    elsewhere?: boolean;
    canManage: boolean;
}) {
    const { database_logins, site } = usePage<Pick<SiteShowPageProps, 'database_logins' | 'site'>>().props;
    const roomy = useRoomy();
    const [adding, setAdding] = useState(false);
    const [removing, setRemoving] = useState<DatabaseLogin | null>(null);
    const mayAdd = canManage && !elsewhere;
    if (!database_logins || nothingToDo(database_logins, mayAdd)) return null;
    const { logins, most, needs_setup } = database_logins;
    // Somebody must lose their access at any time, so removal never waits for the setup.
    const setup = waiting(needs_setup, site?.setup_status, canManage);
    const canAdd = mayAdd && !setup;
    const add = canAdd && hasRoom(database_logins) && (site?.setup_status ?? 'ok') === 'ok' && (
        <Button size={roomy ? 'sm' : 'md'} aria-haspopup="dialog" onClick={() => setAdding(true)}>
            Add login
        </Button>
    );
    return (
        <Card as="section" aria-labelledby="people-logins-title">
            <CardHeader
                id="people-logins-title"
                title="Logins for people and tools"
                icon="team"
                actions={logins?.length ? add : undefined}
            />
            {!logins ? (
                <div className="flex h-24 items-center border-t border-line-muted px-4">
                    <Skeleton className="w-48" />
                </div>
            ) : logins.length === 0 ? (
                <div className="border-t border-line-muted">
                    <EmptyState art="keys" level="h3" bare title="Only your app has a login" action={add}>
                        Give each person their own. You can remove one at any time, and the app does not notice.
                    </EmptyState>
                </div>
            ) : (
                <People
                    siteId={siteId}
                    logins={logins}
                    most={most}
                    setup={setup}
                    elsewhere={elsewhere}
                    onRemove={canManage ? setRemoving : undefined}
                />
            )}
            {canManage && (
                <>
                    <AddLogin
                        siteId={siteId}
                        tunnel={tunnel}
                        logins={logins}
                        open={adding && canAdd}
                        onClose={() => setAdding(false)}
                    />
                    <RemoveLogin siteId={siteId} login={removing} onClose={() => setRemoving(null)} />
                </>
            )}
        </Card>
    );
}

function nothingToDo({ logins }: DatabaseLogins, mayAdd: boolean) {
    return !mayAdd && !logins?.length;
}

function hasRoom({ logins, most }: DatabaseLogins) {
    return logins === null || logins.length < most;
}

/** What has to happen before anybody knows more about these logins. */
function waiting(needed: boolean | undefined, status: SetupStatus | undefined, canManage: boolean) {
    if (!needed || status === 'unknown') return undefined;
    if (status === 'pending' || status === 'running') return 'Sokmo checks these logins at the end of the site setup.';
    return canManage
        ? 'Run site setup again. Sokmo then checks these logins.'
        : 'Ask an owner or admin to run site setup again. Sokmo then checks these logins.';
}

function People({
    siteId,
    logins,
    most,
    setup,
    elsewhere,
    onRemove,
}: {
    siteId: string;
    logins: DatabaseLogin[];
    most: number;
    setup?: string;
    elsewhere?: boolean;
    onRemove?: (login: DatabaseLogin) => void;
}) {
    const Row = useRoomy() ? WideRow : SheetRow;
    return (
        <>
            <p className="px-4 pb-3 text-[12.5px] leading-[18px] text-fg-muted">
                {setup ??
                    (elsewhere
                        ? 'Your app does not use the address of this database, so there is no tunnel for these logins.'
                        : onRemove
                          ? 'Give each person their own. You can remove one at any time, and the app does not notice.'
                          : 'Each person has their own. Owners and admins add and remove them.')}
            </p>
            <ul aria-labelledby="people-logins-title" className="divide-y divide-line-muted border-t border-line-muted">
                {logins.map((login) => (
                    <li key={login.id}>
                        <Row
                            login={login}
                            next={setup ? problem(login).known : guidance(login, !!onRemove)}
                            onCheck={
                                onRemove && !setup && login.problem === 'unconfirmed'
                                    ? () => check(siteId, login)
                                    : undefined
                            }
                            onRemove={onRemove && (() => onRemove(login))}
                        />
                    </li>
                ))}
            </ul>
            {onRemove && logins.length >= most && (
                <p className="border-t border-line-muted px-4 py-3 text-[12.5px] leading-[18px] text-fg-muted">
                    A site can have {most} logins. Remove one to add another.
                </p>
            )}
        </>
    );
}

function Mark() {
    return (
        <span aria-hidden="true" className={cn(tile.md, 'border border-line bg-subtle text-fg-2')}>
            <Key size={18} />
        </span>
    );
}

const problems = {
    gone: {
        state: 'Gone',
        known: 'This login can no longer sign in.',
        next: 'This login can no longer sign in. Remove it and add it again.',
    },
    unconfirmed: {
        state: 'Not confirmed',
        known: 'Sokmo does not know yet whether it still works.',
        next: 'The server did not confirm that this login still works.',
    },
    unfinished: {
        state: 'Not finished',
        known: 'The server did not confirm this login.',
        next: 'The server did not confirm this login. Remove it and add it again.',
    },
};

function problem(login: DatabaseLogin) {
    return problems[login.problem ?? 'unfinished'];
}

function guidance(login: DatabaseLogin, canManage: boolean) {
    if (canManage) return problem(login).next;
    if (login.problem === 'unconfirmed') return `${problem(login).next} Ask an owner or admin to check it.`;
    const reason = login.problem === 'gone' ? 'This login is gone.' : problems.unfinished.known;
    return `${reason} Ask an owner or admin to remove it and add it again.`;
}

function check(siteId: string, login: DatabaseLogin) {
    router.post(
        `/sites/${siteId}/database/logins/${login.id}/check`,
        {},
        {
            preserveScroll: true,
            ...visitToast({ loading: 'Checking the login…', failed: 'Couldn’t check the login. Try again.' }),
        },
    );
}

interface RowProps {
    login: DatabaseLogin;
    next: string;
    onCheck?: () => void;
    onRemove?: () => void;
}

function May({ login }: { login: DatabaseLogin }) {
    if (!login.ready) {
        return <span className="shrink-0 text-[12px] font-medium text-attention-fg">{problem(login).state}</span>;
    }
    const { word, icon: Picture } = may[login.access];
    return (
        <span
            className={cn(
                'inline-flex h-6 shrink-0 items-center gap-1.5 rounded-md border px-2 text-[12px] leading-none font-medium whitespace-nowrap',
                login.access === 'write'
                    ? 'border-accent-line bg-accent-muted text-accent-fg'
                    : 'border-line text-fg-2',
            )}
        >
            <Picture size={14} aria-hidden="true" />
            {word}
        </span>
    );
}

function WideRow({ login, next, onCheck, onRemove }: RowProps) {
    return (
        <div className={cn('flex min-h-14 items-center gap-3 py-2.5 pl-4', onRemove ? 'pr-3' : 'pr-4')}>
            <Mark />
            <div className="min-w-0 flex-1">
                <h3 title={login.label} className="truncate text-[13px] leading-5 font-medium text-fg">
                    {login.label}
                </h3>
                <p className={cn('text-[12px] leading-4 text-fg-muted', login.ready && 'truncate')}>
                    {login.ready ? <code title={login.username}>{login.username}</code> : next}
                </p>
            </div>
            <May login={login} />
            {onCheck && (
                <Button size="sm" variant="default" onClick={onCheck}>
                    Check again<span className="sr-only"> for {login.label}</span>
                </Button>
            )}
            {onRemove && (
                <Button size="sm" variant="invisible" aria-haspopup="dialog" onClick={onRemove}>
                    Remove<span className="sr-only"> the login of {login.label}</span>
                </Button>
            )}
        </div>
    );
}

function SheetRow({ login, next, onCheck, onRemove }: RowProps) {
    return (
        <SettingRow
            mark={<Mark />}
            name={login.label}
            note={
                login.ready ? (
                    `${may[login.access].word} · ${login.username}`
                ) : (
                    <span className="text-attention-fg">{problem(login).state}</span>
                )
            }
            about={login.ready ? may[login.access].about : next}
        >
            {(close) => (
                <>
                    {login.ready && (
                        <dl className="flex items-center gap-3 rounded-lg border border-line bg-sunken py-1.5 pr-1.5 pl-3">
                            <div className="min-w-0 flex-1">
                                <dt className="text-[11.5px] leading-4 text-fg-muted">User</dt>
                                <dd className="font-mono text-[12.5px] leading-5 text-fg [overflow-wrap:anywhere]">
                                    {login.username}
                                </dd>
                            </div>
                            <CopyButton variant="invisible" aria-label="Copy user" value={login.username} />
                        </dl>
                    )}
                    {onRemove && (
                        <SheetActions
                            items={[
                                ...(onCheck
                                    ? [
                                          {
                                              label: 'Check again',
                                              icon: Refresh,
                                              onSelect: () => {
                                                  close();
                                                  onCheck();
                                              },
                                          },
                                      ]
                                    : []),
                                {
                                    label: 'Remove login',
                                    icon: Trash,
                                    danger: true,
                                    onSelect: () => {
                                        close();
                                        onRemove();
                                    },
                                },
                            ]}
                        />
                    )}
                </>
            )}
        </SettingRow>
    );
}

type Errors = { label?: string; login?: string };

/** What went wrong, in words for this form. Nothing when the person closed the question who they are. */
function explain(error: unknown): Errors | null {
    if (error instanceof HttpCancelledError) return null;
    const { status, data } = error instanceof HttpResponseError ? error.response : { status: 0, data: '' };
    if (status === 429) return { login: 'Too many tries. Wait a minute.' };
    if (status === 422) {
        try {
            const { errors } = JSON.parse(data) as { errors: Record<string, string[]> };
            return { label: errors.label?.[0], login: errors.login?.[0] ?? errors.access?.[0] };
        } catch {
            // Said below.
        }
    }
    return { login: 'Sokmo got no answer. Look at the list before you try again.' };
}

/** The form, and then in the same window the password: the only time that anybody sees it. */
function AddLogin({
    siteId,
    tunnel,
    logins,
    open,
    onClose,
}: {
    siteId: string;
    tunnel?: string | null;
    logins: DatabaseLogins['logins'];
    open: boolean;
    onClose: () => void;
}) {
    const [label, setLabel] = useState('');
    const [access, setAccess] = useState<Access>('read');
    const [errors, setErrors] = useState<Errors>({});
    const [busy, setBusy] = useState(false);
    const [made, setMade] = useState<{ label: string; access: Access; login: AppLogin } | null>(null);
    const field = useRef<HTMLInputElement>(null);
    const mounted = useRef(true);
    useEffect(() => {
        mounted.current = true;
        return () => {
            mounted.current = false;
        };
    }, []);
    // Each time it opens fresh, and a closed window holds no password.
    useEffect(() => {
        if (open) return;
        setMade(null);
        setLabel('');
        setAccess('read');
        setErrors({});
    }, [open]);
    useHideWhenIdle(made !== null, onClose);

    async function send(event: FormEvent) {
        event.preventDefault();
        if (busy) return;
        const name = label.trim();
        if (!name) {
            setErrors({ label: 'Enter a name.' });
            field.current?.focus();
            return;
        }
        setBusy(true);
        setErrors({});
        try {
            const response = await http.getClient().request({
                method: 'post',
                url: `/sites/${siteId}/database/logins`,
                headers: { Accept: 'application/json' },
                data: { label: name, access },
            });
            const login = JSON.parse(response.data) as AppLogin;
            if (typeof login?.password !== 'string') throw new Error('Invalid login response');
            if (mounted.current) setMade({ label: name, access, login });
        } catch (error) {
            const found = explain(error);
            if (mounted.current && found) {
                setErrors(found);
                if (found.label) field.current?.focus();
            }
        } finally {
            if (mounted.current) setBusy(false);
            router.reload({ only: ['database_logins'] });
        }
    }

    const unavailable = made && logins?.find((row) => row.username === made.login.user && !row.ready);
    if (unavailable) {
        const { state, next } = problem(unavailable);
        return (
            <Dialog open={open} onClose={onClose} title={state} size="lg" closeButton>
                {next}
            </Dialog>
        );
    }

    return (
        <Dialog
            open={open}
            onClose={onClose}
            // A tap beside the window would lose the password for good.
            locked={busy || made !== null}
            title={
                made
                    ? `${made.label} can ${made.access === 'write' ? 'read and change' : 'read'} the database`
                    : 'Add login'
            }
            size="lg"
        >
            {made ? (
                <Once siteId={siteId} login={made.login} tunnel={tunnel} onDone={onClose} />
            ) : (
                <form noValidate onSubmit={(event) => void send(event)} className="flex flex-col gap-4">
                    {errors.login && <Banner tone="danger">{errors.login}</Banner>}
                    <Field label="Who or what is it for?" error={errors.label}>
                        {({ id, describedBy, invalid }) => (
                            <TextInput
                                ref={field}
                                id={id}
                                data-autofocus
                                aria-describedby={describedBy}
                                aria-invalid={invalid || undefined}
                                autoComplete="off"
                                maxLength={60}
                                placeholder="Monthly report"
                                value={label}
                                onChange={(event) => setLabel(event.target.value)}
                            />
                        )}
                    </Field>
                    <Choice
                        legend="What may it do?"
                        name="access"
                        value={access}
                        onChange={setAccess}
                        options={(['read', 'write'] as const).map((value) => {
                            const { word, about, icon: Picture } = may[value];
                            return {
                                value,
                                label: (
                                    <span className="flex items-center gap-1.5">
                                        <Picture size={14} aria-hidden="true" className="shrink-0" />
                                        {word}
                                        {value === 'read' && <ChoiceBadge mark="suggested" className="ml-auto" />}
                                    </span>
                                ),
                                description: about,
                            };
                        })}
                    />
                    <ActionBar cancel={onClose} busy={busy}>
                        <Button type="submit" loading={busy} loadingText="Adding">
                            Add login
                        </Button>
                    </ActionBar>
                </form>
            )}
        </Dialog>
    );
}

function Once({
    siteId,
    login,
    tunnel,
    onDone,
}: {
    siteId: string;
    login: AppLogin;
    tunnel?: string | null;
    onDone: () => void;
}) {
    const start = useRef<HTMLDivElement>(null);
    // The form was scrolled to its button, and that button is gone.
    useEffect(() => {
        start.current?.closest('dialog')?.scrollTo(0, 0);
        start.current?.focus({ preventScroll: true });
    }, []);
    return (
        <>
            <div
                ref={start}
                tabIndex={-1}
                className="flex gap-3 rounded-lg border border-accent-line bg-accent-muted px-3.5 py-3 outline-none"
            >
                <Key size={16} aria-hidden="true" className="mt-0.5 shrink-0 text-accent-fg" />
                <div className="min-w-0">
                    <p className="text-[13px] leading-5 font-medium text-fg">Copy the password now</p>
                    <p className="text-[12.5px] leading-[18px] text-fg-2">
                        Enter these in your database app. Sokmo does not keep the password.
                    </p>
                </div>
            </div>
            <LoginRows login={login} />
            {tunnel ? (
                <div className="flex flex-col gap-1.5">
                    <p className="text-[12.5px] leading-[18px] font-medium text-fg">
                        Then open the tunnel, and keep it open while you work
                    </p>
                    <div className="flex items-center gap-3 rounded-lg border border-line bg-sunken py-1.5 pr-2 pl-3.5">
                        <code className="min-w-0 flex-1 text-[12px] leading-[18px] text-fg [overflow-wrap:anywhere]">
                            <CommandText value={tunnel} />
                        </code>
                        <CopyButton size="sm" variant="invisible" aria-label="Copy tunnel command" value={tunnel} />
                    </div>
                </div>
            ) : (
                <p className="text-[12.5px] leading-[18px] text-fg-2">
                    It works through an SSH tunnel, and for that a person needs a key on this site.{' '}
                    <a
                        className="tap-compact text-fg underline"
                        href={`/sites/${siteId}/settings`}
                        target="_blank"
                        rel="noreferrer"
                    >
                        Add one in Settings
                    </a>
                </p>
            )}
            <p className="text-[12px] leading-[18px] text-fg-muted">This window closes after 5 minutes without use.</p>
            <ActionBar>
                <CopyButton
                    label="Copy all"
                    value={[
                        `Host: ${login.host}`,
                        `Port: ${login.port}`,
                        `Database: ${login.database}`,
                        `User: ${login.user}`,
                        `Password: ${login.password}`,
                        `Address: ${login.url}`,
                        ...(tunnel ? [`Tunnel: ${tunnel}`] : []),
                    ].join('\n')}
                />
                <Button onClick={onDone}>I saved it</Button>
            </ActionBar>
        </>
    );
}

function RemoveLogin({ siteId, login, onClose }: { siteId: string; login: DatabaseLogin | null; onClose: () => void }) {
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);
    // The words stay while the window closes.
    const last = useRef(login);
    if (login) last.current = login;
    const shown = last.current;
    useEffect(() => setError(null), [login]);
    const remove = () =>
        login &&
        router.delete(`/sites/${siteId}/database/logins/${login.id}`, {
            preserveScroll: true,
            onStart: () => {
                setBusy(true);
                setError(null);
            },
            onSuccess: onClose,
            onError: (errors) => setError(Object.values(errors)[0] ?? 'Couldn’t remove the login. Try again.'),
            onFinish: () => setBusy(false),
        });
    return (
        <Dialog
            open={login !== null}
            onClose={onClose}
            locked={busy}
            title={`Remove the login of ${shown?.label ?? 'this person'}?`}
            size="lg"
        >
            {error && <Banner tone="danger">{error}</Banner>}
            <div className="grid grid-cols-1 sm:grid-cols-[minmax(0,1fr)_36px_minmax(0,1fr)]">
                <Side title="Goes now" icon="token" going>
                    <Line icon="user">{shown?.username}</Line>
                    {shown?.problem === 'gone' ? (
                        <Line icon="link">Gone from the server</Line>
                    ) : (
                        <Line icon="link">Any open connections</Line>
                    )}
                </Side>
                <Cut />
                <Side title="Stays as it is" icon="database">
                    <Line icon="database">All data</Line>
                    <Line icon="home">Your app and its own login</Line>
                </Side>
            </div>
            <ActionBar cancel={onClose} busy={busy} focusCancel>
                <Button variant="destructive" loading={busy} loadingText="Removing" onClick={remove}>
                    Remove login
                </Button>
            </ActionBar>
        </Dialog>
    );
}
