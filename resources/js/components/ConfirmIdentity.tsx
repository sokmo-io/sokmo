import { tile } from '@/components/Tile';
import { usePage } from '@inertiajs/react';
import { useEffect, useRef, useState, useSyncExternalStore, type FormEvent } from 'react';

import { Button } from '@/components/Button';
import { CodeInput, EMPTY_CODE } from '@/components/CodeInput';
import { Dialog, useNextStep } from '@/components/Dialog';
import { Field, ValidationMessage } from '@/components/Field';
import { PasswordInput } from '@/components/PasswordInput';
import { Icon, type IconSource } from '@/components/Icon';
import { ChevronRight, ExternalLink, Fingerprint, Lock, PasswordField, PhoneCode } from '@/components/icons';
import { cn } from '@/lib/cn';
import { answer, confirmWith, currentQuestion, subscribe, type Proof } from '@/lib/confirmIdentity';
import type { Reason } from '@/lib/confirmReason';
import { initials } from '@/lib/format';
import { getPasskey, passkeyError, usePasskeySupport } from '@/lib/passkeys';
import type { SavedPasskey } from '@/types/pages';

type Method = 'passkey' | 'code' | 'password';

const WAYS: Array<{ method: Method; label: string; with: string; icon: IconSource }> = [
    { method: 'passkey', label: 'Passkey', with: 'a passkey', icon: Fingerprint },
    { method: 'code', label: '2FA code', with: 'a 2FA code', icon: PhoneCode },
    { method: 'password', label: 'Password', with: 'your password', icon: PasswordField },
];

/** What a way that this account does not have yet is good for. */
const OFFERS: Partial<Record<Method, string>> = {
    passkey: 'Next time one touch, nothing to type',
    code: 'A stolen password is not enough then',
};

/** The way that worked last time in this browser. */
const LAST = 'sokmo:confirm-with';

function lastWay(): string | null {
    try {
        return localStorage.getItem(LAST);
    } catch {
        return null;
    }
}

/** The one "Confirm it's you" dialog. The panel opens it when a sensitive action needs it. */
export function ConfirmIdentity() {
    const question = useSyncExternalStore(subscribe, currentQuestion, () => null);
    // The form stays while the dialog closes.
    const [last, setLast] = useState(question);
    if (question && question !== last) setLast(question);

    return (
        <Dialog
            open={question !== null}
            onClose={() => question && answer(question.id, false)}
            title={<Title last={!last?.reason.signIn} first={last?.reason.newPasskey} />}
            description="Sokmo won’t ask again for 15 minutes."
            closeButton
            size="md"
        >
            {last && (
                <ConfirmForm key={last.id} id={last.id} methods={last.methods} reason={last.reason} also={last.also} />
            )}
        </Dialog>
    );
}

/** From another dialog this is the end of what was asked there, marked as in the removal of a site. A new passkey still
 * has its own step after this one. */
function Title({ last, first = false }: { last: boolean; first?: boolean }) {
    const next = useNextStep();
    return (
        <span className="flex items-center justify-between gap-3">
            Confirm it’s you
            {next && (last || first) && (
                <span className="flex shrink-0 gap-1">
                    <span className="sr-only">{first ? ', step 1 of 2' : ', the last step'}</span>
                    <i aria-hidden="true" className="h-[3px] w-6 rounded-[2px] bg-accent-fg" />
                    <i
                        aria-hidden="true"
                        className={cn('h-[3px] w-6 rounded-[2px]', first ? 'bg-line-strong' : 'bg-accent-fg')}
                    />
                </span>
            )}
        </span>
    );
}

function ConfirmForm({ id, methods, reason, also }: { id: number; methods: string[]; reason: Reason; also: string[] }) {
    const { auth, passkeys } = usePage<{ passkeys?: SavedPasskey[] }>().props;
    const supported = usePasskeySupport();
    const ways = WAYS.filter((way) => methods.includes(way.method) && (way.method !== 'passkey' || supported));
    const [method, setMethod] = useState<Method>(() => {
        const last = lastWay();
        return (ways.find((way) => way.method === last) ?? ways[0])?.method ?? 'password';
    });
    /** Also one that the account does not have, when it can be set up here and now. */
    const others = WAYS.filter(
        (way) =>
            way.method !== method &&
            (ways.includes(way) ||
                (!reason.signIn && !methods.includes(way.method) && (way.method !== 'passkey' || supported))),
    );
    const [password, setPassword] = useState('');
    const [digits, setDigits] = useState(EMPTY_CODE);
    const [error, setError] = useState('');
    const [busy, setBusy] = useState(false);
    const field = useRef<HTMLInputElement>(null);
    const boxes = useRef<Array<HTMLInputElement | null>>([]);
    const passkey = useRef<AbortController | null>(null);
    useEffect(() => () => passkey.current?.abort(), []);

    async function send(proof: Proof) {
        const failed = await confirmWith(proof);
        setBusy(false);
        if (failed === null) {
            try {
                if (ways.length > 1) localStorage.setItem(LAST, method);
            } catch {
                // Without storage the first way opens next time.
            }
            answer(id, true);
            return;
        }
        setError(failed);
        setPassword('');
        setDigits(EMPTY_CODE);
        (method === 'code' ? boxes.current[0] : field.current)?.focus();
    }

    async function withPasskey() {
        const controller = new AbortController();
        passkey.current = controller;
        try {
            const credential = await getPasskey(controller.signal, 'confirm');
            if (!controller.signal.aborted) await send({ credential });
        } catch (problem) {
            if (controller.signal.aborted) return;
            setBusy(false);
            setError(
                reason.newPasskey && (problem as Error).name !== 'Error'
                    ? 'No passkey was used. Try one you already have, or choose another way.'
                    : passkeyError(problem),
            );
        }
    }

    function check(proof?: Proof) {
        if (busy) return;
        setError('');
        setBusy(true);
        void (proof ? send(proof) : withPasskey());
    }

    /** Leaves for the settings, so what was asked is called off. */
    function submit(event: FormEvent) {
        event.preventDefault();
        if (busy) return;
        if (method === 'passkey') {
            check();
        } else if (method === 'code' && !digits.every(Boolean)) {
            setError('Enter the six-digit code from your app.');
            boxes.current[digits.indexOf('')]?.focus();
        } else if (method === 'password' && !password) {
            setError('Enter your password.');
            field.current?.focus();
        } else {
            check(method === 'code' ? { code: digits.join('') } : { password });
        }
    }

    function choose(next: Method) {
        if (next === method) return;
        // The prompt of the browser may still be open.
        passkey.current?.abort();
        setBusy(false);
        setMethod(next);
        setPassword('');
        setDigits(EMPTY_CODE);
        setError('');
    }

    return (
        <form onSubmit={submit} noValidate className="flex flex-col gap-4">
            {/* Tells a password manager which account this is. */}
            <input type="text" autoComplete="username" value={auth.user?.email ?? ''} readOnly hidden />
            <Picture name={auth.user?.name ?? ''} reason={reason} also={also} busy={busy} refused={Boolean(error)} />
            {/* As tall for each way, so the button below stays where it is. */}
            <div className="flex min-h-[74px] flex-col">
                {method === 'passkey' ? (
                    <div className="flex flex-1 flex-col justify-center gap-2">
                        <div className="flex items-center gap-3.5">
                            <span
                                className={cn(
                                    tile.lg,
                                    'bg-accent-muted text-accent-fg',
                                    busy && 'motion-safe:animate-pulse',
                                )}
                            >
                                <Fingerprint size={20} />
                            </span>
                            <p className="min-w-0 text-[12.5px] leading-[18px] text-pretty text-fg-2 [overflow-wrap:anywhere]">
                                {busy
                                    ? 'Answer the question of your device.'
                                    : reason.newPasskey
                                      ? `Use a passkey you already have${known(passkeys)}.`
                                      : 'Use your fingerprint, your face or the PIN of your device.'}
                            </p>
                        </div>
                        {error && (
                            <div role="alert">
                                <ValidationMessage>{error}</ValidationMessage>
                            </div>
                        )}
                    </div>
                ) : (
                    <Field
                        key={method}
                        label={
                            method === 'code' ? 'Code from your authenticator app' : 'Password of your Sokmo account'
                        }
                        error={error || undefined}
                    >
                        {({ id: control, describedBy, invalid }) =>
                            method === 'code' ? (
                                <CodeInput
                                    id={control}
                                    digits={digits}
                                    inputs={boxes}
                                    invalid={invalid}
                                    describedBy={describedBy}
                                    readOnly={busy}
                                    onDigits={(next) => {
                                        setError('');
                                        setDigits(next);
                                    }}
                                    onComplete={(code) => check({ code })}
                                />
                            ) : (
                                <PasswordInput
                                    ref={field}
                                    id={control}
                                    data-autofocus
                                    // Choosing a way moves the focus; opening the dialog is up to Dialog.
                                    autoFocus
                                    name="password"
                                    autoComplete="current-password"
                                    aria-describedby={describedBy}
                                    aria-invalid={invalid}
                                    value={password}
                                    onChange={(event) => {
                                        setError('');
                                        setPassword(event.target.value);
                                    }}
                                />
                            )
                        }
                    </Field>
                )}
            </div>
            <Button
                type="submit"
                size="lg"
                className="w-full"
                loading={busy}
                loadingText={method === 'passkey' ? 'Waiting for your device' : 'Checking'}
                data-autofocus={method === 'passkey' || undefined}
            >
                {method === 'passkey' ? 'Continue with passkey' : 'Confirm'}
            </Button>
            {others.length > 0 && (
                <ul aria-label="Other ways to confirm" className="overflow-hidden rounded-lg border border-line">
                    {others.map((way) => (
                        <li key={way.method} className="border-line-muted not-first:border-t">
                            <OtherWay
                                way={way}
                                ready={ways.includes(way)}
                                disabled={busy && method !== 'passkey'}
                                onPress={() => choose(way.method)}
                            />
                        </li>
                    ))}
                </ul>
            )}
        </form>
    );
}

/** Where to look for it, by the names that the person gave. */
function known(passkeys: SavedPasskey[] = []) {
    const names = passkeys.map(({ name }) => `“${name}”`);
    return names.length > 0 && names.length < 4 ? `: ${names.join(' or ')}` : '';
}

/** The person on one side, what they asked for on the other, and the lock between them. */
function Picture({
    name,
    reason,
    also,
    busy,
    refused,
}: {
    name: string;
    reason: Reason;
    also: string[];
    busy: boolean;
    refused: boolean;
}) {
    const line = cn('h-0 flex-1 border-t-2 border-dashed', refused ? 'border-danger-line' : 'border-line-strong');
    return (
        <div className="flex flex-col items-center gap-3 rounded-lg border border-line bg-sunken px-4 pt-4 pb-3.5">
            <div aria-hidden="true" className="flex w-full max-w-[260px] items-center">
                <span className="grid size-10 place-items-center rounded-full border border-line-strong bg-raised text-[13px] font-semibold text-fg">
                    {initials(name)}
                </span>
                <i className={line} />
                <span
                    className={cn(
                        'grid size-8 place-items-center rounded-full border transition-colors duration-200',
                        refused
                            ? 'border-danger-line bg-danger-muted text-danger-fg'
                            : 'border-accent-line bg-accent-muted text-accent-fg',
                        busy && 'motion-safe:animate-pulse',
                    )}
                >
                    <Lock size={16} />
                </span>
                <i className={line} />
                <span className="grid size-10 place-items-center rounded-lg border border-line-strong bg-raised text-fg">
                    <Icon name={reason.icon} size={18} />
                </span>
            </div>
            <div className="text-center text-[13px] leading-[18px] font-medium text-balance text-fg">
                {[reason.text, ...also].map((text) => (
                    <p key={text}>{text}</p>
                ))}
                {reason.newPasskey && (
                    <p className="text-[12.5px] font-normal text-fg-muted">You save the new one after this step.</p>
                )}
            </div>
        </div>
    );
}

function OtherWay({
    way,
    ready,
    disabled,
    onPress,
}: {
    way: (typeof WAYS)[number];
    ready: boolean;
    disabled: boolean;
    onPress: () => void;
}) {
    const row = 'flex min-h-12 w-full items-center gap-3 px-3.5 py-2 text-left hover:bg-hover disabled:opacity-45';
    const icon = <Icon name={way.icon} size={18} className="shrink-0 text-fg-muted" />;
    if (ready)
        return (
            <button type="button" disabled={disabled} onClick={onPress} className={row}>
                {icon}
                <span className="min-w-0 flex-1 text-[13px] leading-[18px] font-medium text-fg">Use {way.with}</span>
                <ChevronRight size={16} className="shrink-0 text-fg-muted" />
            </button>
        );
    // In a tab of its own, so what was filled in here stays.
    return (
        <a href="/settings/security" target="_blank" rel="noopener" className={row}>
            {icon}
            <span className="min-w-0 flex-1 text-[13px] leading-[18px] font-medium text-fg">
                {way.label}
                <span className="block text-[12px] leading-4 font-normal text-fg-muted">{OFFERS[way.method]}</span>
            </span>
            <span className="flex shrink-0 items-center gap-1.5 rounded-md border border-accent-line bg-accent-muted px-2.5 py-1 text-[12px] leading-4 font-medium text-accent-fg">
                Set up
                <ExternalLink size={12} aria-hidden="true" />
                <span className="sr-only">, opens a new tab</span>
            </span>
        </a>
    );
}
