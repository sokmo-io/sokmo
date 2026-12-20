import { FormLayout } from '@/layouts/FormLayout';
import { ActionBar } from '@/components/ActionBar';
import { router, useForm } from '@inertiajs/react';
import { Check, Mcp, Plus, Token } from '@/components/icons';
import { useEffect, useId, useRef, useState, type FormEvent, type KeyboardEvent, type ReactNode } from 'react';

import { CopyButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { LineChart } from '@/components/charts';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput, ValidationMessage } from '@/components/Field';
import { Banner, FormAlert } from '@/components/FormAlert';
import { Ident } from '@/components/Ident';
import { Time } from '@/components/Time';
import { SettingsLayout } from '@/layouts/SettingsLayout';
import { useFlash } from '@/hooks/useFlash';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { cn } from '@/lib/cn';
import type { AccessToken, McpTool, TokenScope } from '@/types/models';
import type { AgentsIndexPageProps } from '@/types/pages';

/** A scope as E's tiny mono chip; admin is set in amber because it can change the most. */
function Scope({ scope }: { scope: TokenScope }) {
    return (
        <span
            className={cn(
                'inline-flex h-[17px] items-center rounded-[3px] border px-[5px] font-mono text-[10px] leading-none',
                scope === 'admin' ? 'border-attention-line text-attention-fg' : 'border-line-strong/70 text-fg-muted',
            )}
        >
            {scope}
        </span>
    );
}

const SCOPES: Array<{ value: TokenScope; label: string; description: string }> = [
    { value: 'read', label: 'Read', description: 'List, status and logs' },
    {
        value: 'deploy',
        label: 'Deploy',
        description: 'Also deploy, roll back and restart processes',
    },
    {
        value: 'admin',
        label: 'Admin',
        description: 'Also create sites and install commands, set environment keys and read Config values',
    },
];

const rank: Record<TokenScope, number> = { read: 0, deploy: 1, admin: 2 };

/** A token of `held` scope may call a tool that needs `needs`: each scope includes the ones below it. */
function allows(held: TokenScope, needs: TokenScope): boolean {
    return (rank[held] ?? 0) >= (rank[needs] ?? 0);
}

interface TokenForm {
    name: string;
    scope: TokenScope;
}

export default function AgentsIndex({ tokens, mcp_url, tools, can_manage }: AgentsIndexPageProps) {
    const canManage = can_manage === true;
    const { token: newToken } = useFlash();
    const form = useForm<TokenForm>({ name: '', scope: 'deploy' });
    const formRef = useRef<HTMLFormElement>(null);
    const newTokenRef = useRef<HTMLHeadingElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const [revoking, setRevoking] = useState<string | null>(null);
    const [revokeError, setRevokeError] = useState<string | null>(null);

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
        form.post('/agents/tokens', {
            preserveScroll: true,
            onSuccess: () => form.reset(),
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

    const inventory = (
        <div className="flex min-w-0 flex-col gap-3.5">
            <Card as="section" aria-labelledby="mcp-label">
                <CardHeader
                    id="mcp-label"
                    title="MCP server"
                    icon="mcp"
                    description="the URL every client connects to"
                    actions={
                        <span className="num text-[11.5px] text-fg-muted">
                            <b className="font-medium text-fg">{tools.length}</b> tools
                        </span>
                    }
                />
                <div className="flex items-center gap-2 px-4 pt-1 pb-4">
                    <span className="flex min-w-0 flex-1 items-center gap-2.5 rounded-md border border-line bg-sunken px-3 py-[7px]">
                        <Mcp size={14} aria-hidden="true" className="shrink-0 text-accent-fg" />
                        <code
                            title={mcp_url}
                            className="min-w-0 truncate font-mono text-[12.5px] leading-[18px] text-fg"
                        >
                            {mcp_url}
                        </code>
                    </span>
                    <CopyButton value={mcp_url} label="Copy" />
                </div>
            </Card>

            <Card as="section" aria-labelledby="tokens-title">
                <CardHeader
                    id="tokens-title"
                    title="Tokens"
                    icon="token"
                    description="MCP access"
                    actions={
                        <span className="num text-[11.5px] text-fg-muted">
                            <b className="font-medium text-fg">{tokens.length}</b> active
                            {tokens.length > 0 && <> · {used} used</>}
                        </span>
                    }
                />
                {revokeError && (
                    <div className="px-4 pt-1 pb-2">
                        <FormAlert messages={[revokeError]} />
                    </div>
                )}
                {tokens.length === 0 ? (
                    <EmptyState
                        bare
                        art="agents"
                        title="No tokens yet"
                        action={
                            canManage && (
                                <EmptyStateAction onClick={() => formRef.current?.querySelector('input')?.focus()}>
                                    Name a token
                                </EmptyStateAction>
                            )
                        }
                    >
                        {canManage
                            ? 'Create a scoped token to connect your agent to this workspace.'
                            : 'An owner or admin can make one for your agents.'}
                    </EmptyState>
                ) : (
                    <ul className="flex flex-col px-2 pb-2">
                        {tokens.map((token) => (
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
                    </ul>
                )}
            </Card>
        </div>
    );
    return (
        <SettingsLayout
            title="Agents"
            description={
                <>
                    Give Claude Code, Codex or any MCP client a token. They can list sites, read logs, deploy and roll
                    back, as far as the token&apos;s scope allows, and everything they touch goes in the diary.
                </>
            }
        >
            {newToken && (
                <Card
                    as="section"
                    tone="success"
                    aria-labelledby="new-token-title"
                    className="flex flex-col gap-3 px-4 py-3.5 ui-enter"
                >
                    <div className="flex items-start gap-3">
                        <span
                            aria-hidden="true"
                            className="grid size-7 shrink-0 place-items-center rounded-md bg-success-muted text-success-fg"
                        >
                            <Token size={14} />
                        </span>
                        <div className="flex min-w-0 flex-col gap-0.5">
                            <h2
                                ref={newTokenRef}
                                tabIndex={-1}
                                id="new-token-title"
                                className="w-fit text-title outline-offset-4"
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
                    Only owners and admins can make or revoke tokens. You can see which ones exist.
                </Banner>
            )}

            <FormLayout asideAt="2xl" aside={canManage && inventory}>
                {canManage ? (
                    <Card as="section" aria-labelledby="make-title">
                        <CardHeader
                            id="make-title"
                            title="New token"
                            icon="token"
                            description="shown once, stored as a hash"
                        />
                        <form ref={formRef} onSubmit={submit} className="flex flex-col gap-4 px-4 pt-2 pb-4" noValidate>
                            <Field label="Name" hint="Where it lives, like “laptop” or “CI”." error={form.errors.name}>
                                {({ id, describedBy, invalid }) => (
                                    <TextInput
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
                            <ScopePicker
                                value={form.data.scope}
                                onChange={(value) => form.setData('scope', value)}
                                error={form.errors.scope}
                            />
                            <ActionBar
                                cancel={() => {
                                    form.reset();
                                    form.clearErrors();
                                }}
                                busy={form.processing}
                            >
                                <Button type="submit" icon={Plus} loading={form.processing} loadingText="Creating…">
                                    Create token
                                </Button>
                            </ActionBar>
                        </form>
                    </Card>
                ) : (
                    inventory
                )}
            </FormLayout>

            <ConnectClient url={mcp_url} />

            <ToolMatrix tools={tools} />
        </SettingsLayout>
    );
}

// ---------------------------------------------------------------- token rows

/** One token as E's agent row: a glyph tile, the mono name and scope chip, what it did last, when, and Revoke. */
function TokenRow({ token, revoke }: { token: AccessToken; revoke: ReactNode }) {
    const calls = token.calls_per_day.length > 0 ? token.calls_per_day : null;
    const recent = token.last_used_at ? Date.now() - new Date(token.last_used_at).getTime() < 3600_000 : false;
    return (
        <li className="ui-lift relative flex flex-wrap items-center gap-x-3 gap-y-2 rounded-md px-2 py-2.5 hover:bg-hover [&+&]:before:absolute [&+&]:before:inset-x-2 [&+&]:before:top-0 [&+&]:before:h-px [&+&]:before:bg-line">
            <span
                aria-hidden="true"
                className={cn(
                    'grid size-7 shrink-0 place-items-center rounded-md border',
                    recent ? 'border-transparent bg-accent-muted text-accent-fg' : 'border-line bg-raised text-fg-2',
                )}
            >
                <Token size={14} />
            </span>
            <span className="flex min-w-0 flex-[1_1_180px] max-lg:basis-[calc(100%-2.5rem)] flex-col gap-[3px]">
                <span className="flex min-w-0 items-center gap-2">
                    <span className="lg:truncate font-mono text-[12.5px] font-medium text-fg" title={token.name}>
                        {token.name}
                    </span>
                    <Scope scope={token.scope} />
                </span>
                <TokenMeta token={token} />
            </span>
            {calls && (
                <span className="w-24 shrink-0 max-lg:hidden">
                    <LineChart
                        points={calls.map((day) => ({
                            v: day.count,
                            t: day.date,
                        }))}
                        label={`Calls per day by ${token.name}: ${calls[calls.length - 1]?.count ?? 0} on the last day`}
                        height={24}
                        tone="neutral"
                        yMin={0}
                    />
                </span>
            )}
            <span className="flex shrink-0 flex-col items-end gap-[3px] text-right font-mono text-[11px] text-fg-muted max-lg:ml-10 max-lg:items-start max-lg:text-left">
                <span className={cn(recent && 'text-accent-fg')}>
                    {token.last_used_at ? (
                        <>
                            {recent && (
                                <i
                                    aria-hidden="true"
                                    className="mr-1.5 inline-block size-1.5 rounded-full bg-current align-middle"
                                />
                            )}
                            <Time at={token.last_used_at} prefix="used " />
                        </>
                    ) : (
                        'never used'
                    )}
                </span>
                <Time at={token.created_at} mode="date" prefix="made " className="text-fg-subtle" />
            </span>
            <div className="ml-auto">{revoke}</div>
        </li>
    );
}

/** "deploy_site · 203.0.113.7": the last MCP tool the token called, and from where. */
function TokenMeta({ token }: { token: AccessToken }) {
    if (!token.last_used_at || (!token.last_tool && !token.last_ip)) {
        return <span className="font-mono text-[11px] text-fg-subtle">no calls yet</span>;
    }
    return (
        <span className="flex min-w-0 flex-wrap items-center gap-x-1.5 font-mono text-[11px] text-fg-subtle">
            {token.last_tool && <code className="text-fg-2">{token.last_tool}</code>}
            {token.last_tool && token.last_ip && <span aria-hidden="true">·</span>}
            {token.last_ip && <Ident kind="ip" value={token.last_ip} />}
        </span>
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
                description="Any agent using it loses access at once, mid-task or not. You can make a new token any time."
                locked={busy}
            >
                <ActionBar cancel={() => setOpen(false)} busy={busy} focusCancel>
                    <Button
                        variant="destructive"
                        loading={busy}
                        loadingText="Revoking…"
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

// --------------------------------------------------------------- scope picker

/** Three radio rows. The selected row's fill stays inside the column: no bleed past the page's edge. */
function ScopePicker({
    value,
    onChange,
    error,
}: {
    value: TokenScope;
    onChange: (value: TokenScope) => void;
    error?: string;
}) {
    const id = useId();
    return (
        <fieldset className="flex flex-col gap-1.5" aria-describedby={error ? `${id}-error` : undefined}>
            <legend className="mb-1.5 text-[12.5px] font-medium text-fg">Scope</legend>
            <div className="flex flex-col gap-1">
                {SCOPES.map((option) => (
                    <label
                        key={option.value}
                        className="flex min-h-10 cursor-pointer items-start gap-2.5 rounded-md border border-line px-2.5 py-2 transition-colors duration-[120ms] hover:border-line-strong has-checked:border-accent-line has-checked:bg-accent-muted has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-(--color-ring)"
                    >
                        <input
                            type="radio"
                            name="scope"
                            value={option.value}
                            checked={value === option.value}
                            onChange={() => onChange(option.value)}
                            className="mt-0.5 size-4 shrink-0 accent-accent focus-visible:outline-none"
                        />
                        <span className="flex min-w-0 flex-col gap-0.5">
                            <span className="text-[12.5px] font-medium text-fg">{option.label}</span>
                            <span className="text-[12px] leading-snug text-fg-muted">{option.description}</span>
                        </span>
                    </label>
                ))}
            </div>
            {error && <ValidationMessage id={`${id}-error`}>{error}</ValidationMessage>}
        </fieldset>
    );
}

// ------------------------------------------------------------ connect a client

type ClientKey = 'claude' | 'codex' | 'json';

const CLIENTS: Array<{ key: ClientKey; label: string; where: string }> = [
    { key: 'claude', label: 'Claude Code', where: 'Run it in a terminal.' },
    { key: 'codex', label: 'Codex', where: 'Add it to ~/.codex/config.toml.' },
    {
        key: 'json',
        label: 'JSON',
        where: 'For clients that read an mcpServers file (Cursor, Claude Desktop and others).',
    },
];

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
    const [active, setActive] = useState<ClientKey>('claude');
    const id = useId();
    const tabRefs = useRef<Array<HTMLButtonElement | null>>([]);
    const client = CLIENTS.find((item) => item.key === active) ?? CLIENTS[0];
    const text = snippet(client.key, url);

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
                description="Paste this, then put a token from above where it says YOUR_TOKEN."
            />
            <div className="flex flex-col gap-3 px-4 pb-4">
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
                                    '-mb-px h-9 border-b-2 text-[12.5px] font-medium transition-colors duration-[120ms] focus-inset pointer-coarse:h-10',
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
                            <code>{text}</code>
                        </pre>
                    </div>
                </div>
            </div>
        </Card>
    );
}

// ----------------------------------------------------------------- tool matrix

/** Each MCP tool against the three scopes: a ✓ where a token of that scope may call it. */
function ToolMatrix({ tools }: { tools: McpTool[] }) {
    return (
        <Card as="section" aria-labelledby="tools-title">
            <CardHeader
                id="tools-title"
                title="What agents can call"
                icon="agent"
                description="MCP tools, with the lowest token scope that may call each one."
            />
            <div className="px-4 pb-2">
                <ul className="divide-y divide-line-muted lg:hidden">
                    {tools.map((tool) => (
                        <li key={tool.name} className="py-2.5 text-xs text-fg-muted">
                            {/* The name with the lowest scope that may call it; the description under it. */}
                            <span className="flex items-center justify-between gap-2">
                                <code className="font-mono text-[12px] font-medium text-fg">{tool.name}</code>
                                <Scope scope={tool.scope} />
                            </span>
                            <p className="mt-0.5">{tool.description}</p>
                        </li>
                    ))}
                </ul>
                <table className="hidden w-full border-collapse text-left lg:table">
                    <thead>
                        <tr className="lbl border-b border-line">
                            <th scope="col" className="py-2 pr-4 font-medium">
                                Tool
                            </th>
                            <th scope="col" className="hidden py-2 pr-4 font-medium sm:table-cell">
                                What it does
                            </th>
                            {SCOPES.map((scope) => (
                                <th key={scope.value} scope="col" className="w-12 py-2 text-center font-medium sm:w-16">
                                    {scope.label}
                                </th>
                            ))}
                        </tr>
                    </thead>
                    <tbody>
                        {tools.map((tool) => (
                            <tr
                                key={tool.name}
                                className="border-b border-line-muted transition-colors duration-[120ms] last:border-b-0 hover:bg-hover"
                            >
                                <th scope="row" className="py-2.5 pr-4 align-baseline font-normal">
                                    <span className="flex flex-wrap items-center gap-x-2 gap-y-1">
                                        <code className="font-mono text-[12px] font-medium text-fg">{tool.name}</code>
                                        <Scope scope={tool.scope} />
                                    </span>
                                    <span className="mt-0.5 block text-[12px] text-fg-muted sm:hidden">
                                        {tool.description}
                                    </span>
                                </th>
                                <td className="hidden py-2.5 pr-4 align-baseline text-[12.5px] text-fg-muted sm:table-cell">
                                    {tool.description}
                                </td>
                                {SCOPES.map((scope) => (
                                    <td key={scope.value} className="py-2.5 text-center align-baseline">
                                        {allows(scope.value, tool.scope) ? (
                                            <span role="img" aria-label={`${scope.label} may call it`}>
                                                <Check
                                                    size={14}
                                                    strokeWidth={2}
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
                                    </td>
                                ))}
                            </tr>
                        ))}
                    </tbody>
                </table>
            </div>
        </Card>
    );
}
