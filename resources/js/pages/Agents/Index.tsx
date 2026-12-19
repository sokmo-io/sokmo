import { router, useForm } from '@inertiajs/react';
import { useEffect, useRef, useState, type FormEvent } from 'react';

import { ConfirmButton, CopyButton } from '@/components/Actions';
import { Badge } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Choice, Field, TextInput } from '@/components/Field';
import { Banner, FormAlert } from '@/components/FormAlert';
import { Icon } from '@/components/Icon';
import { PageHeader } from '@/components/PageHeader';
import { useFlash } from '@/hooks/useFlash';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { cn } from '@/lib/cn';
import { formatDateTime, timeAgo } from '@/lib/format';
import type { Tone } from '@/lib/oyen';
import type { TokenScope } from '@/types/models';
import type { AgentsIndexPageProps } from '@/types/pages';

const scopeTone: Record<TokenScope, Tone> = {
    read: 'neutral',
    deploy: 'warn',
    admin: 'bad',
};

interface TokenForm {
    name: string;
    scope: TokenScope;
}

export default function AgentsIndex({ tokens, mcp_url, tools, can_manage }: AgentsIndexPageProps) {
    const canManage = can_manage !== false;
    const { token: newToken } = useFlash();
    const form = useForm<TokenForm>({ name: '', scope: 'deploy' });
    const formRef = useRef<HTMLFormElement>(null);
    const newTokenRef = useRef<HTMLHeadingElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const [revoking, setRevoking] = useState<number | null>(null);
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

    function revoke(id: number, name: string) {
        router.delete(`/agents/tokens/${id}`, {
            preserveScroll: true,
            onStart: () => {
                setRevoking(id);
                setRevokeError(null);
            },
            onError: (errors) => setRevokeError(Object.values(errors)[0] ?? `Oyen couldn’t revoke “${name}”.`),
            onFinish: () => setRevoking(null),
        });
    }

    return (
        <>
            <PageHeader
                icon="agent"
                title="Agents"
                description={
                    <>
                        Give Claude Code, Codex or any MCP client a token. They can list sites, read logs, deploy and
                        roll back, as far as the token&apos;s scope allows, and everything they touch goes in the diary.
                    </>
                }
            />

            <section aria-labelledby="mcp-label" className="flex flex-col gap-1.5">
                <h2 id="mcp-label" className="text-sm font-semibold">
                    MCP server URL
                </h2>
                <div className="flex flex-wrap items-center gap-2">
                    <code className="min-w-0 flex-[1_1_240px] rounded-md border border-line bg-subtle px-3 py-1.5 font-mono text-[13px] leading-5 break-all text-fg">
                        {mcp_url}
                    </code>
                    <CopyButton value={mcp_url} label="Copy URL" />
                </div>
            </section>

            {newToken && (
                <section
                    aria-labelledby="new-token-title"
                    className="flex flex-col gap-3 rounded-md border border-success-line bg-success-muted p-4 motion-safe:animate-enter"
                >
                    <div className="flex items-start gap-2.5">
                        <Icon name="badge-up" size={16} className="mt-0.5 text-success-fg" />
                        <div className="flex min-w-0 flex-col gap-0.5">
                            <h2
                                ref={newTokenRef}
                                tabIndex={-1}
                                id="new-token-title"
                                className="w-fit text-sm font-semibold outline-offset-4"
                            >
                                Here is your new token
                            </h2>
                            <p className="text-sm text-fg">
                                Copy it now. It is shown only once; Sokmo keeps just a hash.
                            </p>
                        </div>
                    </div>
                    <div className="flex flex-wrap items-center gap-2 sm:pl-6">
                        <code className="min-w-0 flex-[1_1_280px] rounded-md border border-line bg-canvas px-3 py-1.5 font-mono text-[13px] leading-5 break-all">
                            {newToken}
                        </code>
                        <CopyButton value={newToken} label="Copy token" />
                    </div>
                </section>
            )}

            {!canManage && (
                <Banner tone="info">
                    Only owners and admins can make or revoke tokens. You can see which ones exist.
                </Banner>
            )}

            <div
                className={cn('grid grid-cols-1 items-start gap-6', canManage && 'xl:grid-cols-[minmax(0,1fr)_340px]')}
            >
                <Card as="section" aria-labelledby="tokens-title">
                    <CardHeader
                        id="tokens-title"
                        title="Tokens"
                        actions={<span className="text-xs text-fg-muted">{tokens.length} active</span>}
                    />
                    {revokeError && (
                        <div className="border-b border-line-muted p-3">
                            <FormAlert messages={[revokeError]} />
                        </div>
                    )}
                    {tokens.length === 0 ? (
                        <div className="flex flex-col items-center gap-3 px-6 py-8 text-center">
                            <Icon name="ssh-key" size={24} className="text-fg-muted" />
                            <p className="max-w-sm text-sm text-fg-muted">
                                No tokens yet.
                                {canManage &&
                                    ' Make one, then paste it into your agent’s MCP settings with the URL above.'}
                            </p>
                            {canManage && (
                                <Button
                                    variant="default"
                                    size="sm"
                                    icon="ssh-key"
                                    onClick={() => formRef.current?.querySelector('input')?.focus()}
                                >
                                    Make your first token
                                </Button>
                            )}
                        </div>
                    ) : (
                        <ul className="divide-y divide-line-muted">
                            {tokens.map((token) => (
                                <li key={token.id} className="flex flex-wrap items-center gap-x-4 gap-y-2 px-4 py-3">
                                    <Icon name="ssh-key" size={16} className="text-fg-muted" />
                                    <span className="flex min-w-0 flex-[1_1_200px] flex-col gap-0.5">
                                        <span className="flex min-w-0 items-center gap-2">
                                            <span className="truncate text-sm font-medium">{token.name}</span>
                                            <Badge tone={scopeTone[token.scope] ?? 'neutral'}>{token.scope}</Badge>
                                        </span>
                                        <span className="text-xs text-fg-muted">
                                            {token.last_used_at ? `Used ${timeAgo(token.last_used_at)}` : 'Never used'}{' '}
                                            · created {formatDateTime(token.created_at)}
                                        </span>
                                    </span>
                                    {canManage && (
                                        <ConfirmButton
                                            question={`Revoke “${token.name}”?`}
                                            description="Any agent using it loses access at once, mid-task or not. You can make a new token any time."
                                            confirmLabel="Revoke token"
                                            busyLabel="Revoking…"
                                            dialogIcon="ssh-key"
                                            variant="danger"
                                            onConfirm={() => revoke(token.id, token.name)}
                                            busy={revoking === token.id}
                                            disabled={revoking !== null && revoking !== token.id}
                                            srLabel={`“${token.name}”`}
                                        >
                                            Revoke
                                        </ConfirmButton>
                                    )}
                                </li>
                            ))}
                        </ul>
                    )}
                </Card>

                {canManage && (
                    <Card as="section" aria-labelledby="make-title">
                        <CardHeader id="make-title" title="New token" />
                        <form ref={formRef} onSubmit={submit} className="flex flex-col gap-4 p-4" noValidate>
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
                                        required
                                    />
                                )}
                            </Field>
                            <Choice<TokenScope>
                                legend="Scope"
                                name="scope"
                                value={form.data.scope}
                                onChange={(value) => form.setData('scope', value)}
                                error={form.errors.scope}
                                options={[
                                    { value: 'read', label: 'Read', description: 'List, status and logs' },
                                    {
                                        value: 'deploy',
                                        label: 'Deploy',
                                        description: 'Also deploy, roll back and restart processes',
                                    },
                                    {
                                        value: 'admin',
                                        label: 'Admin',
                                        description: 'Also change .env keys and create databases (from v0.2)',
                                    },
                                ]}
                            />
                            <Button
                                type="submit"
                                loading={form.processing}
                                loadingText="Creating…"
                                className="self-start"
                            >
                                Create token
                            </Button>
                        </form>
                    </Card>
                )}
            </div>

            <Card as="section" aria-labelledby="tools-title">
                <CardHeader
                    id="tools-title"
                    title="What agents can call"
                    description="MCP tools, and the token scope each one needs."
                />
                <ul className="divide-y divide-line-muted">
                    {tools.map((tool) => (
                        <li
                            key={tool.name}
                            className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-4 gap-y-0.5 px-4 py-2.5 sm:grid-cols-[220px_minmax(0,1fr)_auto]"
                        >
                            <code className="min-w-0 font-mono text-[13px] font-medium [overflow-wrap:anywhere]">
                                {tool.name}
                            </code>
                            <span className="col-span-2 row-start-2 text-sm text-fg-muted sm:col-span-1 sm:row-start-auto">
                                {tool.description}
                            </span>
                            <span className="col-start-2 row-start-1 justify-self-end sm:col-start-auto sm:row-start-auto">
                                <Badge tone={scopeTone[tool.scope] ?? 'neutral'}>{tool.scope}</Badge>
                            </span>
                        </li>
                    ))}
                </ul>
            </Card>
        </>
    );
}
