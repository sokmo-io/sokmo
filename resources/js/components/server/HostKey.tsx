import { router, useForm, usePage } from '@inertiajs/react';
import { useState } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { ConfirmButton, CopyButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { CommandBox } from '@/components/CommandBox';
import { Field, TextInput } from '@/components/Field';
import { Banner, FormAlert } from '@/components/FormAlert';
import { Time } from '@/components/Time';
import { usePermissions } from '@/hooks/usePermissions';
import { cn } from '@/lib/cn';
import { FINGERPRINT_COMMAND } from '@/lib/hostKey';
import type { ServerDetail } from '@/types/models';

import { ReadOnlyNote } from './bits';

/** Moves to the re-trust button in the host key card. */
export function focusRetrust() {
    const button = document.querySelector<HTMLButtonElement>('[data-retrust] button');
    if (!button) {
        return;
    }
    const reduce = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    button.scrollIntoView({ block: 'center', behavior: reduce ? 'auto' : 'smooth' });
    button.focus({ preventScroll: true });
}

function VerifyHostKey({ server }: { server: ServerDetail }) {
    const form = useForm({ fingerprint: '' });
    return (
        <form
            className="grid gap-3 text-ui"
            onSubmit={(event) => {
                event.preventDefault();
                form.post(`/servers/${server.id}/host-key`, { preserveScroll: true });
            }}
        >
            <p className="prose-width">
                Before Sokmo logs in, run this on the server’s console through your provider. Paste the part starting
                with SHA256 below.
            </p>
            <CommandBox value={FINGERPRINT_COMMAND} label="Copy command" />
            <Field label="Ed25519 host key fingerprint" error={form.errors.fingerprint}>
                {({ id, describedBy, invalid }) => (
                    <TextInput
                        id={id}
                        aria-describedby={describedBy}
                        aria-invalid={invalid}
                        required
                        autoComplete="off"
                        spellCheck={false}
                        placeholder="SHA256:…"
                        value={form.data.fingerprint}
                        onChange={(event) => form.setData('fingerprint', event.target.value)}
                    />
                )}
            </Field>
            <ActionBar>
                <Button type="submit" variant="primary" loading={form.processing}>
                    Verify host key
                </Button>
            </ActionBar>
        </form>
    );
}

export function HostKeyCard({ server, mismatch }: { server: ServerDetail; mismatch: boolean }) {
    const owner = usePermissions().role === 'owner';
    const fingerprint = server.host_key_fingerprint;

    return (
        <Card
            as="section"
            id="host-key"
            aria-labelledby="host-key-title"
            className={cn('scroll-mt-6', mismatch && 'border-danger-line')}
        >
            <CardHeader
                id="host-key-title"
                title="SSH host key"
                icon="ssh-key"
                description={fingerprint && !mismatch ? 'checked on every connection' : undefined}
                actions={
                    fingerprint && !mismatch ? (
                        <Time
                            at={server.host_key_trusted_at}
                            mode="date"
                            prefix="trusted "
                            fallback="trusted"
                            className="font-mono text-[11px] text-fg-muted"
                        />
                    ) : undefined
                }
            />
            <div className="flex flex-col gap-3 border-t border-line px-4 py-3.5">
                {mismatch && (
                    <div role="alert">
                        <Banner tone="danger" title="The server showed a different key, so Sokmo refused to connect.">
                            <p className="leading-relaxed">
                                Either the server was rebuilt or got new host keys, or someone is sitting between Sokmo
                                and the server. Don’t re-trust until you know which.
                            </p>
                            <ol className="mt-2 flex list-decimal flex-col gap-1.5 pl-5 leading-relaxed">
                                <li>
                                    On the server’s own console (your provider’s web console, not SSH), run:
                                    <div className="mt-1.5">
                                        <CommandBox value={FINGERPRINT_COMMAND} label="Copy command" />
                                    </div>
                                </li>
                                <li>
                                    If you rebuilt the server, re-trust its key with the button below. If you didn’t,
                                    stop and find out why the key changed.
                                </li>
                                <li>
                                    {server.connection && !server.provision_started
                                        ? 'Get a new command.'
                                        : 'Retry provisioning, or the deploy that failed.'}
                                </li>
                            </ol>
                        </Banner>
                    </div>
                )}

                {fingerprint ? (
                    <div className="flex flex-col gap-1.5">
                        <span id="fingerprint-label" className="lbl">
                            {mismatch ? 'The key Sokmo trusts' : 'Fingerprint'}
                        </span>
                        <div className="flex flex-wrap items-start gap-2">
                            <code
                                aria-labelledby="fingerprint-label"
                                className="min-w-0 flex-[1_1_260px] select-all rounded-md border border-line bg-code px-3 py-2 font-mono text-[11.5px] leading-relaxed break-all text-code-fg"
                            >
                                {fingerprint}
                            </code>
                            <CopyButton value={fingerprint} label="Copy" />
                        </div>
                        {!mismatch && (
                            <p className="text-[12px] text-fg-muted">
                                If the server ever shows a different key, Sokmo stops and connects to nothing.
                            </p>
                        )}
                    </div>
                ) : owner ? (
                    <VerifyHostKey key={server.id + server.ip_address + server.ssh_port} server={server} />
                ) : (
                    <ReadOnlyNote>An owner must verify the SSH host key before Sokmo can connect.</ReadOnlyNote>
                )}
            </div>

            {fingerprint && (
                <div className="flex flex-wrap items-center gap-x-6 gap-y-3 border-t border-line px-4 py-3.5">
                    {!mismatch && (
                        <div className="flex min-w-0 flex-[1_1_320px] flex-col gap-0.5">
                            <h3 className="text-[13px] font-medium text-fg">Re-trust the SSH host key</h3>
                            <p className="text-[12.5px] text-fg-muted">
                                After a rebuild or key change, forget the old key and verify the new fingerprint before
                                connecting.
                            </p>
                        </div>
                    )}
                    {owner ? (
                        <RetrustButton server={server} mismatch={mismatch} />
                    ) : (
                        <span className="text-[12.5px] text-fg-muted">Only owners can re-trust a host key.</span>
                    )}
                </div>
            )}
        </Card>
    );
}

/**
 * Forgets the pinned host key, after a dialog that says why that is dangerous.
 * Marked `data-retrust` so the header menu can bring focus to it.
 */
function RetrustButton({ server, mismatch }: { server: ServerDetail; mismatch: boolean }) {
    const pageErrors = usePage().props.errors as Record<string, string | undefined> | undefined;
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);

    function retrust() {
        router.delete(`/servers/${server.id}/host-key`, {
            preserveScroll: true,
            onStart: () => {
                setBusy(true);
                setError(null);
            },
            onError: (errors) => setError(Object.values(errors)[0] ?? 'Couldn’t forget the host key.'),
            onFinish: () => setBusy(false),
        });
    }

    return (
        <div data-retrust className="ml-auto flex flex-col items-end gap-2.5">
            <FormAlert title="Couldn’t re-trust it" messages={[error, pageErrors?.server]} />
            <ConfirmButton
                icon="firewall"
                variant={mismatch ? 'primary' : 'danger'}
                question="Re-trust this server’s host key?"
                description={
                    <>
                        <span className="block">
                            Only do this if you rebuilt the server or changed its host keys on purpose.
                        </span>
                        <span className="mt-2 block">
                            Sokmo stops connecting until you verify the new fingerprint or run a new connect command.
                        </span>
                        <span className="mt-2 block">
                            Check the fingerprint on the server’s console first:{' '}
                            <code className="font-mono text-meta text-fg [overflow-wrap:anywhere]">
                                {FINGERPRINT_COMMAND}
                            </code>
                        </span>
                    </>
                }
                confirmLabel="Forget the old key"
                busyLabel="Forgetting…"
                onConfirm={retrust}
                busy={busy}
            >
                Re-trust host key
            </ConfirmButton>
        </div>
    );
}
