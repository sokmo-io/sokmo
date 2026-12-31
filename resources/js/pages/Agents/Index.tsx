import { tile } from '@/components/Tile';
import { Tip } from '@/components/Tip';
import { ActionBar } from '@/components/ActionBar';
import { router, useForm } from '@inertiajs/react';
import { Check, Mcp, Plus, Token } from '@/components/icons';
import { useEffect, useId, useRef, useState, type FormEvent, type KeyboardEvent, type ReactNode } from 'react';

import { CopyButton } from '@/components/Actions';
import { AppExamples, AppProgress, AppState, useAppNews } from '@/components/AppProgress';
import { Button } from '@/components/Button';
import { Card, CardHeader, CardBody } from '@/components/Card';
import { CommandText } from '@/components/CommandBox';
import { Checkbox } from '@/components/Checkbox';
import { LineChart } from '@/components/charts';
import { Cell, cellFrom, columnsFrom, DataTable, Row, type Column } from '@/components/DataTable';
import { Dialog } from '@/components/Dialog';
import { SCOPES, rank, ScopePicker } from '@/components/ScopePicker';
import { Field, TextInput, ValidationMessage } from '@/components/Field';
import { Banner, FormAlert } from '@/components/FormAlert';
import { GuideLink } from '@/components/GuideLink';
import { PageHeader } from '@/components/PageHeader';
import { Fact, Facts, FoldedCard, PhoneList, SheetRow } from '@/components/Phone';
import { Time } from '@/components/Time';
import { useNewIds } from '@/hooks/useChanges';
import { useFlash } from '@/hooks/useFlash';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { useNow } from '@/hooks/useNow';
import { usePersistentChoice } from '@/hooks/usePersistentChoice';
import { useTableSort } from '@/hooks/useTableSort';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { formatNumber, plural } from '@/lib/format';
import { sortRows, timeValue, UNSORTED } from '@/lib/sort';
import type { AccessToken, McpTool, SavedScope, TokenScope } from '@/types/models';
import type { AgentsIndexPageProps, ConnectedApp, SiteChoice } from '@/types/pages';
import { Picker } from '@/components/Picker';

const about =
    'Connect an AI app over MCP and choose its access to this workspace. Each tool call appears in the Diary.';

/** A scope as E's tiny mono chip; admin is set in amber because it can change the most. */
function Scope({ scope, plain = false }: { scope: SavedScope; plain?: boolean }) {
    const chip = (
        <span
            className={cn(
                'inline-flex h-[17px] shrink-0 items-center whitespace-nowrap rounded-[3px] border px-[5px] font-mono text-[10px] leading-none',
                scope === 'admin' ? 'border-attention-line text-attention-fg' : 'border-line-strong/70 text-fg-muted',
            )}
        >
            {scope}
        </span>
    );
    return plain ? chip : <Tip text={scopeWords(scope)}>{chip}</Tip>;
}

const scopeWords = (scope: SavedScope) =>
    SCOPES.find((option) => option.value === scope)?.description ??
    'This version of Sokmo does not know this scope, so it allows nothing';

/** What each scope may do. */
function ScopeList({ className }: { className: string }) {
    return (
        <div className={className}>
            {SCOPES.map(({ value, label, description }) => (
                <p key={value}>
                    <strong className="font-medium text-fg">{label}</strong> · {description}
                </p>
            ))}
        </div>
    );
}

/** On a phone there are no column names to press. */
const sortings = [
    { value: UNSORTED, label: 'Newest first' },
    { value: 'made', label: 'Oldest first' },
    { value: 'name', label: 'Token, A to Z' },
    { value: '-name', label: 'Token, Z to A' },
    { value: '-used', label: 'Used last' },
    { value: 'used', label: 'Used longest ago' },
    { value: 'expires', label: 'Expires first' },
    { value: '-expires', label: 'Expires last' },
];

/** A token of `held` scope may call a tool that needs `needs`: each scope includes the ones below it. */
function allows(held: TokenScope, needs: TokenScope): boolean {
    return (rank[held] ?? 0) >= (rank[needs] ?? 0);
}

interface TokenForm {
    name: string;
    scope: TokenScope;
    expires_in: string;
    /** The chosen sites, or null for every site. */
    sites: string[] | null;
}

export default function AgentsIndex({ grants, tokens, sites, mcp_url, tools, can_manage }: AgentsIndexPageProps) {
    const canManage = can_manage === true;
    const roomy = useRoomy();
    useAppNews(grants, canManage);
    const newApps = useNewIds(grants.map((grant) => grant.id));
    const { token: newToken } = useFlash();
    const form = useForm<TokenForm>({ name: '', scope: 'deploy', expires_in: '90', sites: null });
    const formRef = useRef<HTMLFormElement>(null);
    const newTokenRef = useRef<HTMLHeadingElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const [sorting, setSorting] = useTableSort('sokmo:tokens-sort', tokenColumns);
    const [revoking, setRevoking] = useState<string | null>(null);
    const [revokeError, setRevokeError] = useState<string | null>(null);
    // Signing in covers most clients; a token is for CI and scripts, so its form opens on request.
    const [making, setMaking] = useState(false);

    // A new token appears above the list; take the user to it so they copy it.
    useEffect(() => {
        if (newToken) {
            newTokenRef.current?.focus();
        }
    }, [newToken]);

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        if (!form.data.name.trim()) {
            form.setError('name', 'Give the token a name, like “laptop” or “CI”, so you know which one to revoke.');
            focusError();
            return;
        }
        if (form.data.sites?.length === 0) {
            form.setError('sites', 'Choose at least one site.');
            focusError();
            return;
        }
        form.post('/agents/tokens', {
            preserveScroll: true,
            onSuccess: () => {
                form.reset();
                setMaking(false);
            },
            onError: focusError,
        });
    }

    function revoke(id: string, name: string) {
        router.delete(`/agents/tokens/${id}`, {
            preserveScroll: true,
            onStart: () => {
                setRevoking(id);
                setRevokeError(null);
            },
            onError: (errors) => setRevokeError(Object.values(errors)[0] ?? `Couldn’t revoke “${name}”.`),
            onFinish: () => setRevoking(null),
        });
    }

    const used = tokens.filter((token) => token.last_used_at).length;

    const tokenForm = (
        <form
            ref={formRef}
            onSubmit={submit}
            className="flex flex-col gap-4 border-t border-line px-4 pt-3.5 pb-4"
            noValidate
        >
            <Field label="Name" hint="Where it lives, like “laptop” or “CI”." error={form.errors.name}>
                {({ id, describedBy, invalid }) => (
                    <TextInput
                        autoFocus
                        id={id}
                        aria-describedby={describedBy}
                        aria-invalid={invalid}
                        value={form.data.name}
                        onChange={(event) => {
                            form.setData('name', event.target.value);
                            if (form.errors.name && event.target.value.trim()) {
                                form.clearErrors('name');
                            }
                        }}
                        autoComplete="off"
                        mono
                        required
                    />
                )}
            </Field>
            <Field label="Expires" error={form.errors.expires_in}>
                {({ id, describedBy, invalid }) => (
                    <Picker
                        label="Expires"
                        id={id}
                        describedBy={describedBy}
                        invalid={invalid}
                        value={form.data.expires_in}
                        options={[
                            { value: '90', label: 'In 90 days' },
                            { value: '30', label: 'In 30 days' },
                            { value: 'never', label: 'Never' },
                        ]}
                        onChange={(expires) => form.setData('expires_in', expires)}
                    />
                )}
            </Field>
            <ScopePicker
                value={form.data.scope}
                onChange={(value) => form.setData('scope', value)}
                error={form.errors.scope}
            />
            {sites.length > 0 && (
                <SiteAccess
                    sites={sites}
                    value={form.data.sites}
                    onChange={(value) => {
                        form.setData('sites', value);
                        form.clearErrors('sites');
                    }}
                    error={form.errors.sites}
                />
            )}
            <ActionBar
                cancel={() => {
                    form.reset();
                    form.clearErrors();
                    setMaking(false);
                }}
                busy={form.processing}
            >
                <Button type="submit" icon={Plus} loading={form.processing} loadingText="Creating">
                    Create token
                </Button>
            </ActionBar>
        </form>
    );

    return (
        <>
            <PageHeader
                title="AI clients"
                crumbs={[{ label: 'Connections', href: '/connections' }, { label: 'AI clients' }]}
                description={roomy && about}
            />
            {newToken && (
                <Card
                    as="section"
                    tone="success"
                    aria-labelledby="new-token-title"
                    className="flex flex-col gap-3 px-4 py-3.5 ui-enter"
                >
                    <div className="flex items-start gap-3">
                        <span aria-hidden="true" className={cn(tile.sm, 'bg-success-muted text-success-fg')}>
                            <Token size={16} />
                        </span>
                        <div className="flex min-w-0 flex-col gap-0.5">
                            <h2
                                ref={newTokenRef}
                                tabIndex={-1}
                                id="new-token-title"
                                className="w-fit text-answer outline-offset-4"
                            >
                                Here is your new token
                            </h2>
                            <p className="text-[12.5px] text-fg-2">
                                Copy it now. It is shown only once; Sokmo keeps just a hash.
                            </p>
                        </div>
                    </div>
                    <div className="flex flex-wrap items-center gap-2 sm:pl-10">
                        <code className="min-w-0 flex-[1_1_280px] rounded-md border border-line bg-panel px-3 py-[7px] font-mono text-[12px] leading-[18px] break-all text-fg">
                            {newToken}
                        </code>
                        <CopyButton value={newToken} label="Copy token" />
                    </div>
                </Card>
            )}

            {!canManage && (
                <Banner tone="info">
                    Only owners and admins can connect apps or manage tokens. You can see which ones exist.
                </Banner>
            )}

            <ConnectClient url={mcp_url} />
            {roomy && <ScopeList className="touch-only space-y-1 text-xs text-fg-muted" />}

            <Card as="section" aria-labelledby="apps-title">
                <CardHeader id="apps-title" title="Connected apps" icon="agent" />
                {grants.length ? (
                    <ul className={cn('divide-y divide-line-muted', roomy ? 'px-4 pb-3' : 'border-t border-line')}>
                        {grants.map((grant) => (
                            <AppRow key={grant.id} grant={grant} canManage={canManage} fresh={newApps.has(grant.id)} />
                        ))}
                    </ul>
                ) : (
                    <div className="flex flex-col gap-1.5 px-4 pb-4 text-[12.5px] text-fg-muted">
                        <p>No apps connected to this workspace yet.</p>
                        {canManage && <GuideLink to="ai-clients" />}
                    </div>
                )}
            </Card>

            <Card as="section" aria-labelledby="tokens-title">
                <CardHeader
                    id="tokens-title"
                    title="Access tokens"
                    icon="token"
                    description="for CI and scripts that cannot sign in"
                    className="max-sm:mb-0!"
                    actions={
                        canManage && !making ? (
                            <Button size="sm" icon={Plus} onClick={() => setMaking(true)}>
                                New token
                            </Button>
                        ) : (
                            <span className="num text-[11.5px] text-fg-muted">
                                <b className="font-medium text-fg">{tokens.length}</b> active
                                {tokens.length > 0 && <> · {used} used</>}
                            </span>
                        )
                    }
                />
                {revokeError && (
                    <div className="px-4 pb-2">
                        <FormAlert messages={[revokeError]} />
                    </div>
                )}
                {making && tokenForm}
                {tokens.length === 0 ? (
                    !making && (
                        <p className="border-t border-line px-4 py-3.5 text-[12.5px] text-fg-muted">
                            No tokens. Clients that sign in above don’t need one.
                        </p>
                    )
                ) : !roomy ? (
                    <>
                        {tokens.length > 5 && (
                            <div className="flex px-4 py-2.5">
                                <Picker
                                    label="Order"
                                    size="bar"
                                    value={sorting}
                                    options={sortings}
                                    onChange={setSorting}
                                    className="w-full"
                                />
                            </div>
                        )}
                        <PhoneList rows={sortRows(tokens, tokenColumns, sorting)} noun="token">
                            {(token) => (
                                <PhoneToken key={token.id} token={token}>
                                    <FormAlert messages={[revokeError]} />
                                    {canManage && (
                                        <div className="flex justify-end">
                                            <RevokeButton
                                                token={token}
                                                busy={revoking === token.id}
                                                disabled={revoking !== null && revoking !== token.id}
                                                onConfirm={() => revoke(token.id, token.name)}
                                            />
                                        </div>
                                    )}
                                </PhoneToken>
                            )}
                        </PhoneList>
                    </>
                ) : (
                    <DataTable
                        labelledBy="tokens-title"
                        columns={canManage ? tokenColumns : readOnlyTokenColumns}
                        stack="50rem"
                        sorting={sorting}
                        onSort={setSorting}
                        order="newest first"
                    >
                        {sortRows(tokens, tokenColumns, sorting).map((token) => (
                            <TokenRow
                                key={token.id}
                                token={token}
                                revoke={
                                    canManage && (
                                        <RevokeButton
                                            token={token}
                                            busy={revoking === token.id}
                                            disabled={revoking !== null && revoking !== token.id}
                                            onConfirm={() => revoke(token.id, token.name)}
                                        />
                                    )
                                }
                            />
                        ))}
                    </DataTable>
                )}
            </Card>
            <McpServer url={mcp_url} count={tools.length} />

            <ToolMatrix tools={tools} />
        </>
    );
}

/** The address, for a client that is not in the list above. */
function McpServer({ url, count }: { url: string; count: number }) {
    const roomy = useRoomy();
    const address = (
        <div className="flex items-center gap-2 px-4 pt-1 pb-4 max-sm:p-0">
            <span className="flex min-w-0 flex-1 items-center gap-2.5 rounded-md border border-line bg-sunken px-3 py-[7px]">
                <Mcp size={14} aria-hidden="true" className="shrink-0 text-accent-fg" />
                <code
                    title={url}
                    className="min-w-0 truncate font-mono text-[12.5px] leading-[18px] text-fg max-sm:whitespace-normal max-sm:[overflow-wrap:anywhere]"
                >
                    {url}
                </code>
            </span>
            <CopyButton value={url} label="Copy" />
        </div>
    );
    if (!roomy) {
        return (
            <FoldedCard icon="mcp" title="MCP server" line={url} about="The URL every client connects to.">
                {address}
            </FoldedCard>
        );
    }
    return (
        <Card as="section" aria-labelledby="mcp-label">
            <CardHeader
                id="mcp-label"
                title="MCP server"
                icon="mcp"
                description="the URL every client connects to"
                actions={
                    <span className="num text-[11.5px] text-fg-muted">
                        <b className="font-medium text-fg">{count}</b> tools
                    </span>
                }
            />
            {address}
        </Card>
    );
}

function AppRow({ grant, canManage, fresh }: { grant: ConnectedApp; canManage: boolean; fresh: boolean }) {
    const [open, setOpen] = useState(false);
    const [busy, setBusy] = useState(false);
    const connected = grant.state === 'connected';
    const action = connected ? 'Disconnect' : 'Remove';
    function disconnect() {
        router.delete(`/agents/grants/${grant.id}`, {
            preserveScroll: true,
            onStart: () => setBusy(true),
            onFinish: () => setBusy(false),
        });
    }
    const roomy = useRoomy();
    const button = canManage && (
        <>
            <Button size={roomy ? 'sm' : 'md'} variant="danger" onClick={() => setOpen(true)} aria-haspopup="dialog">
                {action}
            </Button>
            <Dialog
                open={open}
                locked={busy}
                onClose={() => setOpen(false)}
                title={`${action} “${grant.name}”?`}
                description={
                    connected
                        ? `The app will lose access to ${grant.workspace} immediately. You can sign in again to reconnect.`
                        : `The app gets no access to ${grant.workspace}. You can sign in again to connect it.`
                }
            >
                <ActionBar busy={busy} focusCancel cancel={() => setOpen(false)}>
                    <Button variant="destructive" loading={busy} onClick={disconnect}>
                        {action}
                    </Button>
                </ActionBar>
            </Dialog>
        </>
    );
    if (!roomy) {
        return (
            <li className={cn(fresh && 'ui-new-row')}>
                <SheetRow
                    title={<bdi title={grant.name}>{grant.name}</bdi>}
                    end={<Scope scope={grant.scope} plain />}
                    line={<AppState app={grant} />}
                    about={`${grant.workspace} · signed in by ${grant.signed_in_by}`}
                >
                    {(close) => (
                        <>
                            <div className="flex flex-col gap-2 text-[13px] text-fg-muted">
                                <AppProgress app={grant} onLeave={close} />
                                <p>
                                    <strong className="font-medium text-fg">{grant.scope}</strong> ·{' '}
                                    {scopeWords(grant.scope)}
                                </p>
                            </div>
                            <AppExamples examples={grant.examples} />
                            {button && <div className="flex justify-end">{button}</div>}
                        </>
                    )}
                </SheetRow>
            </li>
        );
    }
    return (
        <li className={cn('relative flex flex-wrap items-start gap-3 py-2.5', fresh && 'ui-new-row')}>
            <div className="flex min-w-0 flex-1 flex-col gap-1 text-[12px] text-fg-muted">
                <div className="flex items-center gap-2">
                    <bdi title={grant.name} className="min-w-0 lg:truncate text-[13px] font-medium text-fg">
                        {grant.name}
                    </bdi>
                    <Scope scope={grant.scope} />
                </div>
                <span className="wrap-anywhere">
                    {grant.workspace} · signed in by {grant.signed_in_by}
                </span>
                <AppProgress app={grant} />
            </div>
            {button}
            <AppExamples examples={grant.examples} />
        </li>
    );
}

// ---------------------------------------------------------------- token sites

/** Every site, or a checklist of the ones the token may reach. */
function SiteAccess({
    sites,
    value,
    onChange,
    error,
}: {
    sites: SiteChoice[];
    value: string[] | null;
    onChange: (value: string[] | null) => void;
    error?: string;
}) {
    const id = useId();
    return (
        <div className="flex flex-col gap-1.5">
            <Field
                label="Sites"
                hint={value ? 'It cannot create sites or connect servers.' : 'Includes sites you add later.'}
            >
                {({ id: selectId, describedBy }) => (
                    <Picker
                        label="Sites"
                        id={selectId}
                        describedBy={describedBy}
                        value={value ? 'chosen' : 'all'}
                        options={[
                            { value: 'all', label: 'All sites' },
                            { value: 'chosen', label: 'Only chosen sites' },
                        ]}
                        onChange={(choice) => onChange(choice === 'chosen' ? [] : null)}
                    />
                )}
            </Field>
            {value && (
                <ul
                    aria-label="Chosen sites"
                    className="ui-enter max-h-56 overflow-y-auto rounded-md border border-line p-1"
                >
                    {sites.length > 1 && (
                        <li className="mb-1 border-b border-line-muted pb-1">
                            <label className="flex min-h-8 cursor-pointer items-center gap-2.5 rounded-knob px-2 transition-colors duration-[120ms] hover:bg-hover pointer-coarse:min-h-10">
                                <Checkbox
                                    checked={value.length === sites.length}
                                    indeterminate={value.length > 0 && value.length < sites.length}
                                    onCheckedChange={(checked) => onChange(checked ? sites.map((site) => site.id) : [])}
                                />
                                <span className="text-[12px] text-fg">Select all</span>
                                <span className="num ml-auto text-[11px] text-fg-muted">
                                    {value.length} of {sites.length}
                                </span>
                            </label>
                        </li>
                    )}
                    {sites.map((site) => (
                        <li key={site.id}>
                            <label className="flex min-h-8 cursor-pointer items-center gap-2.5 rounded-knob px-2 transition-colors duration-[120ms] hover:bg-hover pointer-coarse:min-h-10">
                                <Checkbox
                                    checked={value.includes(site.id)}
                                    aria-invalid={Boolean(error)}
                                    aria-describedby={error ? `${id}-error` : undefined}
                                    onCheckedChange={(checked) =>
                                        onChange(
                                            checked
                                                ? [...value, site.id]
                                                : value.filter((chosen) => chosen !== site.id),
                                        )
                                    }
                                />
                                <span className="min-w-0 truncate font-mono text-[12px] text-fg">{site.domain}</span>
                            </label>
                        </li>
                    ))}
                </ul>
            )}
            {error && <ValidationMessage id={`${id}-error`}>{error}</ValidationMessage>}
        </div>
    );
}

// ---------------------------------------------------------------- token rows

/** Which sites a limited token reaches: the domain of one, or a count that names them on hover. */
function TokenSites({ sites }: { sites: string[] }) {
    if (sites.length === 0) {
        return <span className="text-[11.5px] text-attention-fg">No sites left</span>;
    }
    return (
        <span className="truncate text-[11.5px] text-fg-muted" title={sites.join(', ')}>
            {sites.length <= 2 ? sites.join(', ') : `${sites[0]} and ${plural(sites.length - 1, 'more site')}`}
        </span>
    );
}

const tokenColumns: Array<Column<AccessToken>> = [
    { key: 'name', label: 'Token', width: 'minmax(0, 1fr)', value: (token) => token.name },
    { key: 'calls', label: 'Calls, 14 days', width: '7rem', from: '58rem' },
    { key: 'used', label: 'Last used', width: '8rem', value: (token) => timeValue(token.last_used_at) },
    { key: 'made', label: 'Created', width: '8rem', value: (token) => timeValue(token.created_at) },
    { key: 'expires', label: 'Expires', width: '8rem', value: (token) => timeValue(token.expires_at) },
    { key: 'actions', label: 'Actions', width: '4rem', quiet: true },
];
const readOnlyTokenColumns = tokenColumns.slice(0, -1);

/** What a value is, where the column heads are not shown. */
function StackedLabel({ children }: { children: string }) {
    return (
        <span aria-hidden="true" className="text-fg-subtle @min-[50rem]:hidden">
            {children}:{' '}
        </span>
    );
}

/** One token in two lines. Its sheet has the dates, the sites and Revoke. */
function PhoneToken({ token, children }: { token: AccessToken; children: ReactNode }) {
    const now = useNow(30_000);
    const expired = Boolean(token.expires_at) && Date.parse(token.expires_at!) <= now;
    const used = <Time at={token.last_used_at} fallback="Never" />;
    return (
        <li>
            <SheetRow
                title={token.name}
                end={<Scope scope={token.scope} plain />}
                line={token.last_used_at ? <Time at={token.last_used_at} prefix="Last used " /> : 'Never used'}
                lineEnd={
                    token.expires_at && (
                        <Time
                            at={token.expires_at}
                            mode="day"
                            prefix={expired ? 'Expired ' : 'Expires '}
                            className={cn(expired && 'text-danger-fg')}
                        />
                    )
                }
                about={scopeWords(token.scope)}
            >
                <Facts>
                    <Fact name="Scope">{token.scope}</Fact>
                    <Fact name="Last used">{used}</Fact>
                    <Fact name="Created">
                        <Time at={token.created_at} mode="date" />
                    </Fact>
                    <Fact name="Expires">
                        <Time at={token.expires_at} mode="date" fallback="Never" />
                    </Fact>
                    {token.sites && <Fact name="Sites">{token.sites.join(', ') || 'No sites left'}</Fact>}
                </Facts>
                {children}
            </SheetRow>
        </li>
    );
}

/** One token: its name, scope and sites, how much it was used, its dates, and Revoke. */
function TokenRow({ token, revoke }: { token: AccessToken; revoke: ReactNode }) {
    const calls = token.calls_per_day.length > 0 ? token.calls_per_day : null;
    const now = useNow(30_000);
    const recent = token.last_used_at ? now - new Date(token.last_used_at).getTime() < 3600_000 : false;
    const expired = Boolean(token.expires_at) && Date.parse(token.expires_at!) <= now;
    return (
        <Row
            className={cn(
                'min-h-14 items-center py-2.5 font-mono text-[11px] text-fg-muted transition-colors duration-100 hover:bg-hover',
                '@max-[50rem]:flex @max-[50rem]:flex-wrap @max-[50rem]:gap-y-1 @max-[50rem]:pl-14',
                columnsFrom['50rem'],
            )}
        >
            <Cell head className="flex items-center gap-3 @max-[50rem]:-ml-10 @max-[50rem]:flex-[1_1_calc(100%-6rem)]">
                <span
                    aria-hidden="true"
                    className={cn(
                        tile.sm,
                        'border',
                        recent
                            ? 'border-transparent bg-accent-muted text-accent-fg'
                            : 'border-line bg-raised text-fg-2',
                    )}
                >
                    <Token size={16} />
                </span>
                <span className="flex min-w-0 flex-col gap-[3px]">
                    <span className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
                        <span className="text-[12.5px] font-medium text-fg [overflow-wrap:anywhere]">{token.name}</span>
                        <Scope scope={token.scope} />
                    </span>
                    {token.sites && <TokenSites sites={token.sites} />}
                </span>
            </Cell>
            <Cell className={cellFrom['58rem']}>
                {calls && (
                    <LineChart
                        points={calls.map((day) => ({
                            v: day.count,
                            t: day.date,
                        }))}
                        label={`Calls per day by ${token.name}: ${formatNumber(calls.at(-1)?.count)} today`}
                        height={24}
                        tone="neutral"
                        yMin={0}
                    />
                )}
            </Cell>
            <Cell className={cn('@max-[50rem]:order-2', recent && 'text-accent-fg')}>
                <StackedLabel>Last used</StackedLabel>
                {token.last_used_at ? (
                    <>
                        {recent && (
                            <Tip text="Used in the last hour">
                                <span
                                    role="img"
                                    aria-label="Recent activity"
                                    className="mr-1.5 inline-block size-1.5 rounded-full bg-current align-middle"
                                />
                            </Tip>
                        )}
                        <Time at={token.last_used_at} />
                    </>
                ) : (
                    'Never'
                )}
            </Cell>
            <Cell className="@max-[50rem]:order-2">
                <StackedLabel>Created</StackedLabel>
                <Time at={token.created_at} mode="date" />
            </Cell>
            <Cell className={cn('@max-[50rem]:order-2', expired && 'text-danger-fg')}>
                <StackedLabel>Expires</StackedLabel>
                {token.expires_at ? (
                    <Time at={token.expires_at} mode="date" prefix={expired ? 'Expired ' : undefined} />
                ) : (
                    'Never'
                )}
            </Cell>
            {revoke && <Cell className="flex justify-end @max-[50rem]:order-1 @max-[50rem]:ml-auto">{revoke}</Cell>}
        </Row>
    );
}

/** A quiet "Revoke" that only turns red on hover, and asks first. */
function RevokeButton({
    token,
    busy,
    disabled,
    onConfirm,
}: {
    token: AccessToken;
    busy: boolean;
    disabled: boolean;
    onConfirm: () => void;
}) {
    const [open, setOpen] = useState(false);
    const confirmed = useRef(false);

    // Stay open while the request runs, then close.
    useEffect(() => {
        if (confirmed.current && !busy) {
            confirmed.current = false;
            setOpen(false);
        }
    }, [busy]);

    return (
        <>
            <button
                type="button"
                aria-haspopup="dialog"
                disabled={disabled}
                onClick={() => setOpen(true)}
                className="relative z-[1] h-[26px] shrink-0 rounded-md border border-transparent px-2 text-[12px] font-medium text-fg-muted transition-colors duration-[120ms] hover:border-danger-line hover:bg-danger-muted hover:text-danger-fg disabled:cursor-not-allowed disabled:opacity-45 pointer-coarse:h-9"
            >
                Revoke<span className="sr-only"> “{token.name}”</span>
            </button>
            <Dialog
                open={open}
                onClose={() => setOpen(false)}
                title={`Revoke “${token.name}”?`}
                description="Any AI client using it loses access at once, mid-task or not. You can make a new token any time."
                locked={busy}
            >
                <ActionBar cancel={() => setOpen(false)} busy={busy} focusCancel>
                    <Button
                        variant="destructive"
                        loading={busy}
                        loadingText="Revoking"
                        onClick={() => {
                            confirmed.current = true;
                            onConfirm();
                        }}
                    >
                        Revoke token
                    </Button>
                </ActionBar>
            </Dialog>
        </>
    );
}

// ------------------------------------------------------------ connect a client

type ClientKey = 'claude' | 'codex' | 'json';

const CLIENTS: Array<{ key: ClientKey; label: string; where: string }> = [
    { key: 'claude', label: 'Claude Code', where: 'Run in a terminal, then choose Authenticate.' },
    { key: 'codex', label: 'Codex', where: 'Run in a terminal and follow the sign-in link.' },
    {
        key: 'json',
        label: 'Connector',
        where: 'Paste this URL into a Claude or ChatGPT custom connector.',
    },
];

const clientKeys = CLIENTS.map((client) => client.key);

/** The config for each client, with the URL filled in and a placeholder where the token goes. */
function snippet(client: ClientKey, url: string): string {
    switch (client) {
        case 'claude':
            return `claude mcp add --transport http sokmo ${url} --header "Authorization: Bearer YOUR_TOKEN"`;
        case 'codex':
            return [
                '[mcp_servers.sokmo]',
                `url = ${JSON.stringify(url)}`,
                '',
                '[mcp_servers.sokmo.http_headers]',
                'Authorization = "Bearer YOUR_TOKEN"',
            ].join('\n');
        case 'json':
            return JSON.stringify(
                {
                    mcpServers: {
                        sokmo: {
                            url,
                            headers: { Authorization: 'Bearer YOUR_TOKEN' },
                        },
                    },
                },
                null,
                2,
            );
    }
}

function ConnectClient({ url }: { url: string }) {
    const [active, setActive] = usePersistentChoice('sokmo:mcp-client', clientKeys, 'claude');
    const id = useId();
    const tabRefs = useRef<Array<HTMLButtonElement | null>>([]);
    const client = CLIENTS.find((item) => item.key === active) ?? CLIENTS[0];
    const text =
        client.key === 'claude'
            ? `claude mcp add --transport http sokmo ${url}`
            : client.key === 'codex'
              ? `codex mcp add sokmo --url ${url} && codex mcp login sokmo`
              : url;
    const tokenText = snippet(client.key, url);

    function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
        const at = CLIENTS.findIndex((item) => item.key === active);
        const next =
            event.key === 'ArrowRight'
                ? (at + 1) % CLIENTS.length
                : event.key === 'ArrowLeft'
                  ? (at - 1 + CLIENTS.length) % CLIENTS.length
                  : event.key === 'Home'
                    ? 0
                    : event.key === 'End'
                      ? CLIENTS.length - 1
                      : -1;
        if (next < 0) {
            return;
        }
        event.preventDefault();
        setActive(CLIENTS[next].key);
        tabRefs.current[next]?.focus();
    }

    return (
        <Card as="section" aria-labelledby="connect-title">
            <CardHeader
                id="connect-title"
                title="Connect a client"
                icon="terminal"
                description="Sign in through Sokmo to choose a workspace and access level."
            />
            <CardBody className="flex flex-col gap-3">
                <div
                    role="tablist"
                    aria-label="MCP client"
                    className="flex flex-wrap gap-5 border-b border-line"
                    onKeyDown={onKeyDown}
                >
                    {CLIENTS.map((item, index) => {
                        const selected = item.key === active;
                        return (
                            <button
                                key={item.key}
                                ref={(element) => {
                                    tabRefs.current[index] = element;
                                }}
                                type="button"
                                role="tab"
                                id={`${id}-tab-${item.key}`}
                                aria-selected={selected}
                                aria-controls={`${id}-panel`}
                                tabIndex={selected ? 0 : -1}
                                onClick={() => setActive(item.key)}
                                className={cn(
                                    'trim-text -mb-px h-9 border-b-2 text-[12.5px] font-medium transition-colors duration-[120ms] focus-inset max-lg:h-11 max-lg:min-w-11! pointer-coarse:h-11 pointer-coarse:min-w-11!',
                                    selected
                                        ? 'border-accent-fg text-fg'
                                        : 'border-transparent text-fg-muted hover:border-line-strong hover:text-fg',
                                )}
                            >
                                {item.label}
                            </button>
                        );
                    })}
                </div>
                <div
                    role="tabpanel"
                    id={`${id}-panel`}
                    aria-labelledby={`${id}-tab-${client.key}`}
                    className="flex flex-col gap-2"
                >
                    {/* A small terminal: what to do with it and Copy in the header, the snippet below. */}
                    <div className="overflow-hidden rounded-md border border-line bg-sunken">
                        <div className="flex items-center justify-between gap-2 border-b border-line px-3 py-1.5">
                            <p className="text-[12px] text-fg-muted">{client.where}</p>
                            <CopyButton value={text} label="Copy" size="sm" />
                        </div>
                        <pre
                            tabIndex={0}
                            aria-label={`${client.label} configuration`}
                            className="px-3 py-2.5 font-mono text-[11.5px] leading-[18px] text-fg max-lg:whitespace-pre-wrap lg:overflow-x-auto"
                        >
                            <code>
                                <CommandText value={text} />
                            </code>
                        </pre>
                    </div>
                    <details key={client.key} className="text-[12px] text-fg-muted">
                        <summary className="cursor-pointer py-1 font-medium text-fg-2">
                            Use an access token instead
                        </summary>
                        <div className="flex items-center justify-between gap-2 py-2">
                            <p>
                                For CI and scripts, replace YOUR_TOKEN with an access token.
                                {client.key === 'codex' && ' Add this to ~/.codex/config.toml.'}
                            </p>
                            <CopyButton value={tokenText} label="Copy" size="sm" />
                        </div>
                        <pre className="overflow-x-auto rounded-md border border-line bg-sunken p-3 font-mono text-[11.5px] text-fg">
                            <code>{client.key === 'claude' ? <CommandText value={tokenText} /> : tokenText}</code>
                        </pre>
                    </details>
                </div>
            </CardBody>
        </Card>
    );
}

// ----------------------------------------------------------------- tool matrix

const toolColumns: Array<Column<McpTool>> = [
    { key: 'tool', label: 'Tool', width: '16.5rem', value: (tool) => tool.name },
    { key: 'does', label: 'What it does', width: 'minmax(0, 1fr)' },
    ...SCOPES.map((scope) => ({ key: scope.value, label: scope.label, width: '3.5rem', align: 'center' as const })),
];

/** Each MCP tool against the three scopes: a ✓ where a token of that scope may call it. */
function ToolMatrix({ tools }: { tools: McpTool[] }) {
    const [sorting, setSorting] = useTableSort('sokmo:tools-sort', toolColumns);
    const roomy = useRoomy();
    const title = 'What AI clients can call';
    const words = 'MCP tools, with the lowest token scope that may call each one.';
    const table = (
        <DataTable label={title} columns={toolColumns} stack="44rem" sorting={sorting} onSort={setSorting}>
            {sortRows(tools, toolColumns, sorting).map((tool) => (
                <Row
                    key={tool.name}
                    className={cn(
                        'items-baseline py-2.5 transition-colors duration-[120ms] hover:bg-hover',
                        columnsFrom['44rem'],
                        '@max-[44rem]:block',
                    )}
                >
                    <Cell head className="flex flex-wrap items-center gap-x-2 gap-y-1 @max-[44rem]:justify-between">
                        <code className="font-mono text-[12px] font-medium text-fg">{tool.name}</code>
                        <Scope scope={tool.scope} />
                    </Cell>
                    <Cell className="text-[12.5px] text-fg-muted">{tool.description}</Cell>
                    {SCOPES.map((scope) => (
                        // Stacked, the chip next to the name says it.
                        <Cell key={scope.value} className="text-center @max-[44rem]:sr-only">
                            {allows(scope.value, tool.scope) ? (
                                <span role="img" aria-label={`${scope.label} may call it`}>
                                    <Check
                                        size={14}

                                        aria-hidden="true"
                                        className="inline-block text-success-fg"
                                    />
                                </span>
                            ) : (
                                <span className="text-fg-subtle">
                                    <span aria-hidden="true">–</span>
                                    <span className="sr-only">{`${scope.label} may not call it`}</span>
                                </span>
                            )}
                        </Cell>
                    ))}
                </Row>
            ))}
        </DataTable>
    );
    if (!roomy) {
        return (
            <FoldedCard
                icon="agent"
                title={title}
                line={`${plural(tools.length, 'tool')}, and what each scope may do`}
                about={
                    <>
                        {about} {words}
                    </>
                }
            >
                <ScopeList className="space-y-1 text-[12.5px] text-fg-muted" />
                <div className="-mx-4 border-t border-line">{table}</div>
            </FoldedCard>
        );
    }
    return (
        <Card as="section" aria-labelledby="tools-title">
            <CardHeader id="tools-title" title={title} icon="agent" description={words} />
            {table}
        </Card>
    );
}
