import { Link, useForm } from '@inertiajs/react';
import { useId, useRef, useState, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { CommandBox } from '@/components/CommandBox';
import { Dialog } from '@/components/Dialog';
import { FormAlert } from '@/components/FormAlert';
import { Icon } from '@/components/Icon';
import { CircleCheck, Plus } from '@/components/icons';
import { sshCommand } from '@/components/Ident';
import { Summary } from '@/components/server/bits';
import { Choice } from '@/components/server/Found';
import { Spinner } from '@/components/Spinner';
import { SshKeyFields } from '@/components/SshKeyFields';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import type { IconName } from '@/lib/status';
import type { FoundRootKey, ServerDetail } from '@/types/models';

type SavedKey = NonNullable<ServerDetail['root_key_choices']>[number];

const FINGERPRINTS = 'for key in ~/.ssh/*.pub; do ssh-keygen -lf "$key"; done';

/**
 * How a person still gets into the server after the setup turned off SSH passwords: with a key, or through
 * the console of the provider. One question, one button.
 */
export function RootAccess({
    server,
    owner,
    needed,
    blocked,
    starting,
    messages,
    label = 'Continue setup',
    icon,
    disabled = false,
    onStart,
    onKeyChange,
}: {
    server: ServerDetail;
    owner: boolean;
    /** False once the passwords are off or somebody said that they have a console. */
    needed: boolean;
    /** The last setup stopped here, because no owner could be sure to get in. */
    blocked?: 'no-key' | 'no-sign-in';
    starting: boolean;
    messages: Array<string | null | undefined>;
    label?: string;
    icon?: IconName;
    /** The host key is not known yet. */
    disabled?: boolean;
    onStart: (consoleAccess: boolean) => void;
    /** A key was chosen or added. */
    onKeyChange?: () => void;
}) {
    const group = useId();
    const title = useId();
    const [picked, setPicked] = useState<string | null>(null);
    const [missing, setMissing] = useState(false);
    const [open, setOpen] = useState(false);
    const [added, setAdded] = useState('');
    const [choosing, setChoosing] = useState(false);
    const form = useForm({ fingerprint: '' });
    const busy = starting || form.processing;

    const saved = server.root_key_choices;
    const onRoot = (saved ?? []).filter((key) => key.on_root);
    // On root it shows only its public half. Setup needs one that somebody signed in with.
    const proven = onRoot.find((key) => key.signed_in);
    // The key of another owner is enough for the setup. This person may still choose their own.
    const safe = Boolean(proven) || (Boolean(server.access_proven) && !choosing);
    const latest = onRoot.find((key) => key.name === added) ?? onRoot[0];
    const waits = Boolean(server.waits_for_sign_in);
    // Sokmo may wait for another owner while a key of this person is still to be chosen.
    const found = saved && onRoot.length === 0 ? (server.connection?.found_keys ?? []) : [];
    const signIn = found.length === 0 && (waits || onRoot.length > 0 || blocked === 'no-sign-in');
    // Without the install command nobody has looked which keys are there. The setup does.
    const unseen = !server.connection?.reported || (!saved && (owner || blocked === 'no-key'));
    // Sokmo looked, and no owner has a key there. Only an owner can add one.
    const askOwner = !saved && !unseen && !signIn;
    const command = sshCommand(server.ip_address, server.ssh_port);

    const options = signIn
        ? ['sign-in', 'console']
        : [...found.map((key) => key.fingerprint), ...(unseen ? ['own'] : []), ...(saved ? ['add'] : []), 'console'];
    // The server could name any key, so none of them is chosen for the person.
    const chosen = picked && options.includes(picked) ? picked : found.length > 0 || askOwner ? null : options[0];
    const claims = found.find((key) => key.fingerprint === chosen);
    const pick = (value: string) => ({
        name: group,
        checked: chosen === value,
        suggested: false,
        onChange: () => {
            setPicked(value);
            setMissing(false);
            form.clearErrors();
        },
    });

    function go() {
        if (busy) return;
        if (!needed || safe) return onStart(false);
        if (chosen === null) return setMissing(true);
        if (chosen === 'add') return setOpen(true);
        if (!claims) return onStart(chosen === 'console');
        form.transform(() => ({ fingerprint: claims.fingerprint }));
        form.post(`/servers/${server.id}/root-keys/claim`, {
            preserveScroll: true,
            onSuccess: onKeyChange,
            onHttpException: (response) => {
                form.setError(
                    'fingerprint',
                    response.status === 429
                        ? 'Too many attempts. Try again in a minute.'
                        : 'Couldn’t use this key. Reload and try again.',
                );
                return false;
            },
            onNetworkError: () => {
                form.setError('fingerprint', 'The panel didn’t answer. Check your connection and try again.');
                return false;
            },
        });
    }

    const asks = needed && !safe;
    const action = asks && claims ? 'Use this key' : asks && chosen === 'add' ? 'Add my SSH key' : label;
    const waiting = asks && waits && chosen === 'sign-in';
    const bar = (
        <>
            <FormAlert
                messages={[missing ? 'Choose how you get in.' : null, ...Object.values(form.errors), ...messages]}
            />
            <ActionBar cancel="/servers" busy={busy}>
                {!waiting && (
                    <Button
                        icon={action === label ? icon : undefined}
                        variant="primary"
                        disabled={disabled}
                        loading={busy}
                        onClick={go}
                    >
                        {action}
                    </Button>
                )}
            </ActionBar>
        </>
    );
    const adding = saved && (
        <AddKey
            // Stands in two places below, and keeps what somebody types when the page changes.
            key="add"
            open={open}
            server={server}
            keys={saved}
            onClose={() => setOpen(false)}
            onAdded={(name) => {
                setAdded(name);
                // The new key is the way in now, not the console.
                setPicked(null);
                setMissing(false);
                onKeyChange?.();
            }}
        />
    );
    if (!needed || disabled) return <div className="grid w-full gap-3.5">{bar}</div>;
    if (safe) {
        return (
            <div className="grid w-full gap-3.5">
                <div role="status" className="grid grid-cols-[24px_minmax(0,1fr)] gap-x-2.5">
                    <span aria-hidden="true" className="grid h-5 place-items-center text-success-fg">
                        <CircleCheck size={20} />
                    </span>
                    <p className="text-[14px] leading-5 font-medium text-fg">
                        {proven ? 'You can still sign in after setup' : 'An owner can still sign in after setup'}
                    </p>
                    <p className="col-start-2 text-ui text-fg-muted [overflow-wrap:anywhere]">
                        {proven ? (
                            <>
                                With the key <bdi className="font-medium text-fg-2">{proven.name}</bdi>, which is on
                                this server.
                            </>
                        ) : (
                            'Their key is on this server.'
                        )}
                    </p>
                </div>
                {proven && <CommandBox value={command} label="Copy SSH command" />}
                {saved && !proven && found.length > 0 ? (
                    <TextButton disabled={busy} onClick={() => setChoosing(true)}>
                        Choose my own key too
                    </TextButton>
                ) : (
                    saved && <AnotherKey added={added} disabled={busy} onClick={() => setOpen(true)} />
                )}
                {adding}
                {bar}
            </div>
        );
    }
    return (
        <div className="grid w-full gap-3.5">
            <div className="grid gap-1">
                <p id={title} className="text-[14px] leading-5 font-medium text-balance text-fg">
                    {signIn
                        ? owner
                            ? 'Sign in once with your key'
                            : 'An owner signs in once with their key'
                        : found.length > 0
                          ? 'Which key is yours?'
                          : 'How do you get in after setup?'}
                </p>
                <p className="text-ui text-pretty text-fg-muted">
                    Setup turns off SSH passwords.{' '}
                    {signIn
                        ? 'One sign-in shows that the key works.'
                        : found.length > 0
                          ? 'These keys are on the server. Choose one only if your computer shows the same fingerprint.'
                          : 'Then a key or your provider’s console is the only way in.'}
                </p>
            </div>
            <fieldset aria-labelledby={title} disabled={busy} className="min-w-0">
                <div className="@container grid grid-cols-1 gap-2">
                    {signIn && (
                        <Choice {...pick('sign-in')} mark={<Mark name="ssh-key" />} title="With a key">
                            {latest ? (
                                <>
                                    <bdi>{latest.name}</bdi> is on this server.
                                </>
                            ) : (
                                'A key that Sokmo knows: from Settings, or chosen for this server.'
                            )}
                        </Choice>
                    )}
                    {found.map((key) => (
                        <FoundKey key={key.fingerprint} found={key} {...pick(key.fingerprint)} />
                    ))}
                    {!signIn && unseen && (
                        <Choice
                            {...pick('own')}
                            mark={<Mark name="ssh-key" />}
                            title={
                                saved
                                    ? 'With a key that is there already'
                                    : owner
                                      ? 'With my SSH key'
                                      : 'With an owner’s SSH key'
                            }
                        >
                            An owner has it in Settings, and it is in root’s authorized_keys.
                        </Choice>
                    )}
                    {!signIn && saved && (
                        <Choice
                            {...pick('add')}
                            mark={<Plus size={20} className="text-fg-2" />}
                            title={found.length > 0 || unseen ? 'Another key' : 'With my SSH key'}
                        >
                            Add it here, and Sokmo puts it on this server.
                        </Choice>
                    )}
                    <Choice
                        {...pick('console')}
                        mark={<Mark name="terminal" />}
                        title={found.length > 0 ? 'None. I use my provider’s console' : 'With my provider’s console'}
                    >
                        I can open this server there without SSH.
                    </Choice>
                </div>
            </fieldset>
            {signIn && chosen === 'sign-in' && (
                <div className="grid gap-2.5">
                    <p className="text-ui text-fg-2">Run this in a new terminal on your computer:</p>
                    <CommandBox value={command} label="Copy SSH command" />
                </div>
            )}
            {waits && (
                <p role="status" className="flex items-center gap-2 text-ui text-fg-muted">
                    <Spinner size={14} />
                    {chosen === 'sign-in'
                        ? 'Waiting for the sign-in. Setup starts by itself.'
                        : 'Setup also starts by itself after an owner signs in with a key that Sokmo knows.'}
                </p>
            )}
            {signIn && saved && <AnotherKey added={added} disabled={busy} onClick={() => setOpen(true)} />}
            {found.length > 0 && (
                <details className="group -my-1 rounded-lg border border-line">
                    <Summary>See the fingerprint of your key</Summary>
                    <div className="grid gap-2 px-3 pb-3">
                        <p className="text-ui text-fg-muted">Run this on your computer:</p>
                        <CommandBox value={FINGERPRINTS} label="Copy command" />
                    </div>
                </details>
            )}
            {!saved && owner && !signIn && (
                <p className="text-ui text-fg-muted">
                    No key in Settings yet?{' '}
                    <Link className="tap-compact text-accent-fg hover:underline" href="/settings/ssh-keys">
                        Add my SSH key
                    </Link>
                </p>
            )}
            {blocked === 'no-key' && (
                <p className="text-ui text-attention-fg">No matching owner key found. Check both copies of your key.</p>
            )}
            {askOwner && (
                <p className="text-ui text-fg-muted">
                    No owner has a key on this server yet. An owner can add one on this page.
                </p>
            )}
            {server.access_proven && choosing && (
                <TextButton
                    disabled={busy}
                    onClick={() => {
                        setChoosing(false);
                        setMissing(false);
                        form.clearErrors();
                    }}
                >
                    Go on without my own key
                </TextButton>
            )}
            {adding}
            {bar}
        </div>
    );
}

const Mark = ({ name }: { name: IconName }) => <Icon name={name} size={20} className="text-fg-2" />;

function TextButton({
    dialog = false,
    disabled,
    onClick,
    children,
}: {
    dialog?: boolean;
    disabled: boolean;
    onClick: () => void;
    children: string;
}) {
    return (
        <button
            type="button"
            aria-haspopup={dialog ? 'dialog' : undefined}
            disabled={disabled}
            onClick={onClick}
            className="tap-compact justify-self-start text-ui font-medium text-accent-fg hover:underline disabled:opacity-50"
        >
            {children}
        </button>
    );
}

function AnotherKey({ added, disabled, onClick }: { added: string; disabled: boolean; onClick: () => void }) {
    return (
        <div className="grid justify-items-start gap-2">
            {added && (
                <p role="status" className="flex items-start gap-2 text-ui text-fg-2 [overflow-wrap:anywhere]">
                    <CircleCheck size={16} className="mt-px shrink-0 text-success-fg" />
                    <span>
                        <bdi className="font-medium text-fg">{added}</bdi> is on this server now.
                    </span>
                </p>
            )}
            <TextButton dialog disabled={disabled} onClick={onClick}>
                Add another key
            </TextButton>
        </div>
    );
}

function FoundKey({
    found,
    ...pick
}: {
    found: FoundRootKey;
    name: string;
    checked: boolean;
    suggested: boolean;
    onChange: () => void;
}): ReactNode {
    return (
        <Choice {...pick} mark={<Mark name="ssh-key" />} title={<bdi>{found.comment || `${found.kind} key`}</bdi>}>
            <code className="font-mono text-[11.5px] [overflow-wrap:anywhere]">{found.fingerprint}</code>
        </Choice>
    );
}

/** A key from the person's settings, or a new one, goes to root. */
function AddKey({
    open,
    server,
    keys,
    onClose,
    onAdded,
}: {
    open: boolean;
    server: ServerDetail;
    keys: SavedKey[];
    onClose: () => void;
    onAdded: (name: string) => void;
}) {
    const [selected, setSelected] = useState<string | null>(null);
    const [error, setError] = useState('');
    const form = useForm({ name: '', public_key: '' });
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);

    function close() {
        onClose();
        setError('');
        form.resetAndClearErrors();
    }

    function add(key?: SavedKey) {
        if (form.processing) return;
        setSelected(key?.fingerprint ?? null);
        setError('');
        form.transform((data) => (key ? { ssh_key_id: key.id } : data));
        form.post(`/servers/${server.id}/root-keys`, {
            preserveScroll: true,
            onSuccess: () => {
                onAdded(key?.name ?? form.data.name.trim());
                close();
            },
            onError: (errors) => {
                setError(errors.ssh_key_id ?? '');
                focusError();
            },
            onHttpException: (response) => {
                setError(
                    response.status === 429
                        ? 'Too many attempts. Try again in a minute.'
                        : 'Sokmo couldn’t confirm that the key was added. Reload the page and look before you try again.',
                );
                return false;
            },
            onNetworkError: () => {
                setError('The panel didn’t answer. Check your connection and try again.');
                return false;
            },
        });
    }

    return (
        <Dialog
            open={open}
            title="Add my SSH key"
            description="This grants root access. Removing a saved key from Settings leaves it on root until you remove it on the server."
            onClose={close}
            locked={form.processing}
        >
            <form
                ref={formRef}
                noValidate
                className="grid gap-3"
                onSubmit={(event) => {
                    event.preventDefault();
                    add();
                }}
            >
                <FormAlert messages={[error]} />
                {keys.length > 0 && (
                    <ul className="divide-y divide-line-muted border-y border-line">
                        {keys.map((key) => (
                            <li key={key.fingerprint} className="flex items-center justify-between gap-3 py-2.5">
                                <div className="min-w-0 [overflow-wrap:anywhere]">
                                    <div className="text-[13px]">{key.name}</div>
                                    <code className="font-mono text-[11px] text-fg-muted">{key.fingerprint}</code>
                                </div>
                                {key.on_root ? (
                                    <span className="shrink-0 text-[12px] text-success-fg">On root</span>
                                ) : (
                                    <Button
                                        type="button"
                                        size="sm"
                                        variant="default"
                                        disabled={form.processing && selected !== key.fingerprint}
                                        loading={form.processing && selected === key.fingerprint}
                                        onClick={() => add(key)}
                                    >
                                        Add to root
                                    </Button>
                                )}
                            </li>
                        ))}
                    </ul>
                )}
                <h3 className="text-[13px] font-semibold">Paste a new key</h3>
                <SshKeyFields form={form} />
                <ActionBar cancel={close} busy={form.processing}>
                    <Button
                        type="submit"
                        variant="primary"
                        disabled={form.processing && selected !== null}
                        loading={form.processing && !selected}
                    >
                        Save and add to root
                    </Button>
                </ActionBar>
            </form>
        </Dialog>
    );
}
