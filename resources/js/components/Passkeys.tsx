import { HttpCancelledError } from '@inertiajs/core';
import { useForm } from '@inertiajs/react';
import { useEffect, useRef, useState, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { StatusPill } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Card, CardHeader, CardBody } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput } from '@/components/Field';
import { PasswordInput } from '@/components/PasswordInput';
import { Fact, Facts, SheetRow } from '@/components/Phone';
import { Time } from '@/components/Time';
import { useRoomy } from '@/hooks/useWide';
import { addPasskey, passkeyError, usePasskeySupport } from '@/lib/passkeys';
import type { SavedPasskey } from '@/types/pages';

type Action = { mode: 'add' } | { mode: 'rename' | 'remove'; key: SavedPasskey };
const path = '/settings/security/passkeys';

export function Passkeys({ keys, keepLast }: { keys: SavedPasskey[]; keepLast: boolean }) {
    const supported = usePasskeySupport();
    // Each opening gets a new id, so its form starts fresh while the last one may still be closing.
    const [dialog, setDialog] = useState<{ id: number; open: boolean; action: Action }>({
        id: 0,
        open: false,
        action: { mode: 'add' },
    });
    const ask = (action: Action) => setDialog(({ id }) => ({ id: id + 1, open: true, action }));
    const locked = keepLast && keys.length === 1;
    const roomy = useRoomy();

    return (
        <Card as="section" aria-labelledby="passkeys-title">
            <CardHeader id="passkeys-title" title="Passkeys" icon="token" description={`${keys.length} of 10`}>
                {keys.length > 0 && <StatusPill tone="ok">Two-factor sign-in on</StatusPill>}
            </CardHeader>
            <CardBody className="flex flex-col gap-3 text-[12.5px]">
                <p className="leading-relaxed text-fg-muted">
                    Use your fingerprint, face or device PIN to sign in without a password. A passkey also works as a
                    second step after your password.
                    {keys.length > 1 && ' One of them is enough. Your browser decides which one it asks for first.'}
                </p>
                {keys.length > 0 && (
                    <ul className="-mx-4 divide-y divide-line border-y border-line">
                        {keys.map((key) =>
                            !roomy ? (
                                <li key={key.id}>
                                    <SheetRow
                                        title={key.name}
                                        line={<Time prefix="Last used " at={key.last_used_at} fallback="Never used" />}
                                    >
                                        {(close) => (
                                            <>
                                                <Facts>
                                                    <Fact name="Created">
                                                        <Time at={key.created_at} mode="date" />
                                                    </Fact>
                                                    <Fact name="Last used">
                                                        <Time at={key.last_used_at} fallback="Never used" />
                                                    </Fact>
                                                </Facts>
                                                <div className="flex justify-end gap-2">
                                                    <Button
                                                        variant="danger"
                                                        aria-label={`Remove ${key.name}`}
                                                        disabled={locked}
                                                        onClick={() => {
                                                            close();
                                                            ask({ mode: 'remove', key });
                                                        }}
                                                    >
                                                        Remove
                                                    </Button>
                                                    <Button
                                                        variant="default"
                                                        aria-label={`Rename ${key.name}`}
                                                        onClick={() => {
                                                            close();
                                                            ask({ mode: 'rename', key });
                                                        }}
                                                    >
                                                        Rename
                                                    </Button>
                                                </div>
                                            </>
                                        )}
                                    </SheetRow>
                                </li>
                            ) : (
                                <li
                                    key={key.id}
                                    className="flex flex-wrap items-center justify-between gap-2 px-4 py-3"
                                >
                                    <div className="min-w-0">
                                        <p className="font-medium [overflow-wrap:anywhere]">{key.name}</p>
                                        <p className="mt-0.5 text-xs text-fg-muted">
                                            <Time prefix="Created " at={key.created_at} mode="date" /> ·{' '}
                                            <Time prefix="Last used " at={key.last_used_at} fallback="Never used" />
                                        </p>
                                    </div>
                                    <div className="flex gap-2">
                                        <Button
                                            variant="default"
                                            size="sm"
                                            aria-label={`Rename ${key.name}`}
                                            onClick={() => ask({ mode: 'rename', key })}
                                        >
                                            Rename
                                        </Button>
                                        <Button
                                            variant="danger"
                                            size="sm"
                                            aria-label={`Remove ${key.name}`}
                                            disabled={locked}
                                            onClick={() => ask({ mode: 'remove', key })}
                                        >
                                            Remove
                                        </Button>
                                    </div>
                                </li>
                            ),
                        )}
                    </ul>
                )}
                {locked && (
                    <p className="text-fg-muted">
                        Add another passkey or set up an authenticator app before removing this passkey.
                    </p>
                )}
                {supported ? (
                    <Button
                        className="self-start"
                        variant="default"
                        icon="token"
                        disabled={keys.length >= 10}
                        onClick={() => ask({ mode: 'add' })}
                    >
                        Add a passkey
                    </Button>
                ) : (
                    <p className="text-fg-muted">To add a passkey, use a supported browser over HTTPS.</p>
                )}
            </CardBody>
            <PasskeyDialog
                key={dialog.id}
                open={dialog.open}
                action={dialog.action}
                onClose={() => setDialog((last) => ({ ...last, open: false }))}
            />
        </Card>
    );
}

function PasskeyDialog({ open, action, onClose }: { open: boolean; action: Action; onClose: () => void }) {
    const removing = action.mode === 'remove';
    const form = useForm({
        name: action.mode === 'add' ? '' : action.key.name,
        password: '',
        credential: '',
        passkey: '',
    });
    const [waiting, setWaiting] = useState(false);
    const pending = useRef<AbortController | null>(null);
    useEffect(() => () => pending.current?.abort(), []);
    function close() {
        pending.current?.abort();
        onClose();
    }
    const title = removing ? 'Remove passkey' : action.mode === 'add' ? 'Add a passkey' : 'Rename passkey';

    async function submit(event: FormEvent) {
        event.preventDefault();
        form.clearErrors();
        const options = { preserveScroll: true, onSuccess: close, onError: () => form.reset('password') };
        if (action.mode === 'remove') {
            form.transform(({ password }) => ({ password }));
            form.delete(`${path}/${action.key.id}`, options);
            return;
        }
        const name = form.data.name.trim();
        if (!name) {
            form.setError('name', 'Enter a name for this passkey.');
            return;
        }
        if (action.mode === 'rename') {
            form.transform(() => ({ name }));
            form.patch(`${path}/${action.key.id}`, options);
            return;
        }
        setWaiting(true);
        const controller = new AbortController();
        pending.current = controller;
        try {
            const credential = await addPasskey(controller.signal);
            if (controller.signal.aborted) return;
            form.transform(() => ({ name, credential }));
            form.post(path, options);
        } catch (error) {
            if (!controller.signal.aborted && !(error instanceof HttpCancelledError))
                form.setError('passkey', passkeyError(error));
        } finally {
            setWaiting(false);
        }
    }

    return (
        <Dialog
            open={open}
            title={title}
            onClose={close}
            locked={form.processing}
            description={
                removing
                    ? `You won’t be able to sign in to Sokmo with “${action.key.name}”. Confirm with your password.`
                    : undefined
            }
        >
            <form onSubmit={submit} className="flex flex-col gap-4">
                {removing ? (
                    <Field label="Your password" error={form.errors.password}>
                        {({ id, describedBy, invalid }) => (
                            <PasswordInput
                                id={id}
                                data-autofocus
                                name="password"
                                required
                                autoComplete="current-password"
                                aria-invalid={invalid}
                                aria-describedby={describedBy}
                                value={form.data.password}
                                onChange={(event) => form.setData('password', event.target.value)}
                            />
                        )}
                    </Field>
                ) : (
                    <Field
                        label="Passkey name"
                        error={form.errors.name}
                        hint={
                            action.mode === 'add' &&
                            'Your browser then asks where to save it: this device, a password manager, a phone or a security key.'
                        }
                    >
                        {({ id, describedBy, invalid }) => (
                            <TextInput
                                id={id}
                                data-autofocus
                                name="name"
                                maxLength={80}
                                required
                                autoComplete="off"
                                placeholder="MacBook Touch ID"
                                aria-invalid={invalid}
                                aria-describedby={describedBy}
                                value={form.data.name}
                                readOnly={waiting}
                                onChange={(event) => form.setData('name', event.target.value)}
                            />
                        )}
                    </Field>
                )}
                {(form.errors.passkey || form.errors.credential) && (
                    <p role="alert" className="text-xs text-danger-fg">
                        {form.errors.passkey ?? form.errors.credential}
                    </p>
                )}
                <ActionBar cancel={close} busy={form.processing}>
                    <Button
                        type="submit"
                        variant={removing ? 'destructive' : 'primary'}
                        loading={waiting || form.processing}
                    >
                        {title}
                    </Button>
                </ActionBar>
            </form>
        </Dialog>
    );
}
