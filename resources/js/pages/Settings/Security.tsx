import { FormLayout } from '@/layouts/FormLayout';
import { ActionBar } from '@/components/ActionBar';
import { Link, router, useForm, usePage } from '@inertiajs/react';
import { useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react';

import { CopyButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Passkeys } from '@/components/Passkeys';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput } from '@/components/Field';
import { Card, CardHeader } from '@/components/Card';
import { Banner, FormAlert } from '@/components/FormAlert';
import { SettingsLayout } from '@/layouts/SettingsLayout';
import { Check, Monitor, Shield } from '@/components/icons';
import { StatusChip } from '@/components/SettingsNav';
import { Time } from '@/components/Time';
import { notify } from '@/components/Toast';
import { useFlash } from '@/hooks/useFlash';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { cn } from '@/lib/cn';
import { formatDay } from '@/lib/format';
import type { SettingsSecurityPageProps, TwoFactorState } from '@/types/pages';

/** Few enough recovery codes left that it is time to make new ones. */
const LOW_CODES = 3;

type Session = NonNullable<SettingsSecurityPageProps['sessions']>[number];
type SignIn = NonNullable<SettingsSecurityPageProps['recent_sign_ins']>[number];

export default function SettingsSecurity({
    two_factor,
    passkeys = [],
    sessions,
    recent_sign_ins,
    password_changed_at,
}: SettingsSecurityPageProps) {
    const totp = two_factor.totp ?? two_factor.enabled;
    const { recovery_codes } = useFlash();

    return (
        <SettingsLayout title="Security" description="Manage sign-in and recovery for your account.">
            <FormLayout
                asideAt="2xl"
                aside={
                    <>
                        <RecoveryCodesLeft state={two_factor} />
                        {!two_factor.required && <Password changedAt={password_changed_at} />}
                    </>
                }
            >
                {two_factor.required && (
                    <Banner tone="warning" title="Turn on two-factor sign-in to keep using Sokmo">
                        Add a passkey or set up an authenticator app. Owners and admins need a second factor to manage
                        servers and team access.
                    </Banner>
                )}

                {recovery_codes && <RecoveryCodes codes={recovery_codes} />}

                <Passkeys keys={passkeys} keepLast={Boolean(two_factor.must_keep_factor && !totp)} />
                {totp ? (
                    <Enabled state={two_factor} hasPasskey={passkeys.length > 0} />
                ) : two_factor.pending ? (
                    <Pending state={two_factor} />
                ) : (
                    <Off />
                )}

                {sessions && <Sessions sessions={sessions} />}
                <RecentSignIns signIns={recent_sign_ins} />
            </FormLayout>
        </SettingsLayout>
    );
}

// ------------------------------------------------------- the other rows

/** A section's quiet line when Sokmo has nothing to show for it yet. */
function NotReported({ children }: { children: ReactNode }) {
    return (
        <p className="mx-4 mb-4 flex items-center gap-2.5 rounded-md border border-dashed border-line-strong/70 px-3 py-2.5 text-[12px] text-fg-subtle">
            {children}
        </p>
    );
}

function RecoveryCodesLeft({ state }: { state: TwoFactorState }) {
    const left = state.recovery_codes_left;
    const low = left <= LOW_CODES;

    return (
        <Card as="section" aria-labelledby="codes-left-title">
            <CardHeader
                id="codes-left-title"
                title="Recovery codes"
                icon="token"
                description="one-time codes for your second step"
            >
                {state.enabled && (
                    <span className="ml-auto">
                        <StatusChip tone={low ? 'warn' : 'ok'}>{left} left</StatusChip>
                    </span>
                )}
            </CardHeader>
            {state.enabled ? (
                <div className="flex flex-col gap-3 px-4 pt-1 pb-4">
                    <p className="max-w-2xl text-[12.5px] text-fg-muted">
                        Use a code after your password if you lose access to your passkey or authenticator app.
                    </p>
                    {low && (
                        <Banner tone="warning">
                            {left === 0
                                ? 'No recovery codes left. Keep a spare passkey to avoid losing access.'
                                : `Only ${left === 1 ? '1 code' : `${left} codes`} left. Keep a spare passkey for backup.`}
                        </Banner>
                    )}
                </div>
            ) : (
                <NotReported>Recovery codes come with two-factor sign-in. Turn it on to get them.</NotReported>
            )}
        </Card>
    );
}

function Sessions({ sessions }: { sessions: Session[] }) {
    const others = sessions?.filter((session) => !session.current).length ?? 0;

    return (
        <Card as="section" aria-labelledby="sessions-title">
            <CardHeader
                id="sessions-title"
                title="Sessions"
                icon="user"
                description="where you are signed in"
                actions={
                    sessions && sessions.length > 0 ? (
                        <span className="num text-[11.5px] text-fg-muted">
                            <b className="font-medium text-fg">{sessions.length}</b> signed in
                        </span>
                    ) : undefined
                }
            />
            {sessions.length === 0 ? (
                <NotReported>No sessions.</NotReported>
            ) : (
                <>
                    <ul className="flex flex-col px-2 pb-2" aria-label="Where you are signed in">
                        {sessions.map((session) => (
                            <li
                                key={session.id}
                                className="ui-lift flex flex-wrap items-center gap-x-3 gap-y-1 rounded-md px-2 py-2.5 hover:bg-hover"
                            >
                                <span
                                    aria-hidden="true"
                                    className={cn(
                                        'grid size-7 shrink-0 place-items-center rounded-md border',
                                        session.current
                                            ? 'border-transparent bg-success-muted text-success-fg'
                                            : 'border-line bg-raised text-fg-2',
                                    )}
                                >
                                    <Monitor size={14} />
                                </span>
                                <div className="flex min-w-0 flex-[1_1_200px] flex-col gap-[3px]">
                                    <span className="flex flex-wrap items-center gap-x-2 gap-y-1 text-[12.5px] font-medium text-fg">
                                        {session.device || session.browser || 'Unknown device'}
                                        {session.current && <StatusChip tone="ok">this device</StatusChip>}
                                    </span>
                                    <span className="font-mono text-[11px] text-fg-subtle">
                                        {session.device ? session.browser : null}
                                        {session.device && session.browser && session.ip ? ' · ' : ''}
                                        {session.ip}
                                    </span>
                                </div>
                                <span className="font-mono text-[11px] text-fg-muted max-sm:pl-10">
                                    {session.current ? (
                                        'Active now'
                                    ) : (
                                        <Time at={session.last_active_at} prefix="Active " />
                                    )}
                                </span>
                            </li>
                        ))}
                    </ul>
                    {others > 0 && (
                        <p className="border-t border-line px-4 py-3 text-[11.5px] text-fg-muted">
                            Signing out other sessions from here isn’t available yet.
                        </p>
                    )}
                </>
            )}
        </Card>
    );
}

function RecentSignIns({ signIns }: { signIns?: SignIn[] }) {
    const shown = signIns?.slice(0, 10);
    const failed = shown?.filter((signIn) => !signIn.ok).length ?? 0;
    // Until the panel keeps a sign-in history there is nothing to show: no empty card.
    if (!shown) {
        return null;
    }

    return (
        <Card as="section" aria-labelledby="sign-ins-title">
            <CardHeader
                id="sign-ins-title"
                title="Recent sign-ins"
                icon="history"
                description="the last 10"
                actions={
                    failed > 0 ? (
                        <span className="num text-[11.5px] text-danger-fg">
                            {failed === 1 ? '1 failed attempt' : `${failed} failed attempts`}
                        </span>
                    ) : undefined
                }
            />
            {!shown ? (
                <NotReported>Sokmo doesn’t keep a sign-in history yet.</NotReported>
            ) : shown.length === 0 ? (
                <NotReported>No sign-ins recorded yet.</NotReported>
            ) : (
                <ol className="flex flex-col px-2 pb-2" aria-label="The last 10 sign-ins, newest first">
                    {shown.map((signIn, index) => (
                        <li
                            key={`${signIn.at}-${index}`}
                            className="ui-lift grid grid-cols-[8px_minmax(0,1fr)_auto] items-baseline gap-x-3 gap-y-0.5 rounded-md px-2 py-2 hover:bg-hover sm:grid-cols-[8px_10rem_minmax(0,1fr)_auto]"
                        >
                            <i
                                aria-hidden="true"
                                className={cn(
                                    'size-[7px] translate-y-[-1px] self-center rounded-full',
                                    signIn.ok ? 'bg-success-fg' : 'bg-danger-fg',
                                )}
                            />
                            <span className={cn('text-[12.5px] font-medium', signIn.ok ? 'text-fg' : 'text-danger-fg')}>
                                {signIn.ok
                                    ? 'Signed in'
                                    : `Failed${signIn.reason ? `: ${signIn.reason.toLowerCase()}` : ''}`}
                            </span>
                            <span className="min-w-0 font-mono text-[11px] text-fg-subtle max-sm:col-span-2 max-sm:col-start-2 max-sm:row-start-2 [overflow-wrap:anywhere]">
                                {signIn.browser}
                                {signIn.browser && signIn.ip ? ' · ' : ''}
                                {signIn.ip}
                            </span>
                            <Time at={signIn.at} mode="date" className="font-mono text-[11px] text-fg-muted" />
                        </li>
                    ))}
                </ol>
            )}
        </Card>
    );
}

function Password({ changedAt }: { changedAt?: string | null }) {
    return (
        <Card as="section" aria-labelledby="password-title">
            <CardHeader
                id="password-title"
                title="Password"
                icon="https"
                actions={
                    changedAt ? (
                        <Time at={changedAt} prefix="changed " className="font-mono text-[11px] text-fg-muted" />
                    ) : undefined
                }
            />
            <div className="grid gap-2 px-4 pb-4 text-ui text-accent-fg">
                <Link className="hover:underline" href="/settings/profile#password">
                    Change password
                </Link>
                <Link className="hover:underline" href="/settings/profile">
                    View profile and session activity
                </Link>
            </div>
        </Card>
    );
}

// --------------------------------------------------------------------- off

function Off() {
    const errors = (usePage().props.errors ?? {}) as Record<string, string | undefined>;
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);

    function start() {
        router.post(
            '/settings/two-factor',
            {},
            {
                preserveScroll: true,
                onStart: () => {
                    setBusy(true);
                    setError(null);
                },
                onError: (failed) => setError(Object.values(failed)[0] ?? 'Couldn’t start the setup.'),
                onFinish: () => setBusy(false),
            },
        );
    }

    return (
        <Card as="section" aria-labelledby="tfa-title">
            <TwoFactorHeader state={<StatusChip tone="warn">off</StatusChip>} />
            <div className="flex flex-col items-start gap-3 px-4 pt-1 pb-4">
                <p className="max-w-2xl text-[12.5px] leading-relaxed text-fg-muted">
                    Turn it on and sign-in asks for a six-digit code from an authenticator app (1Password, Google
                    Authenticator, Authy, or any TOTP app) after your password.
                </p>
                <FormAlert title="Couldn’t start the setup" messages={[error, errors.code]} className="w-full" />
                <ActionBar>
                    <Button icon="firewall" onClick={start} loading={busy} loadingText="Starting…">
                        Set up an authenticator app
                    </Button>
                </ActionBar>
            </div>
        </Card>
    );
}

/** The box header shared by every two-factor state. */
function TwoFactorHeader({ title = 'Authenticator app', state }: { title?: string; state: ReactNode }) {
    return (
        <CardHeader
            icon="firewall"
            id="tfa-title"
            title={title}
            description="a code from your phone after the password"
        >
            <span className="ml-auto">{state}</span>
        </CardHeader>
    );
}

// ----------------------------------------------------------------- pending

/** "JBSW Y3DP EHPK 3PXP": easier to read out and type. */
function groupSecret(secret: string): string {
    return secret.replace(/\s+/g, '').replace(/(.{4})(?=.)/g, '$1 ');
}

/**
 * The QR code as an <img>: an SVG loaded as an image runs no scripts and
 * reaches nothing else on the page, so the server's markup never becomes DOM.
 */
function qrSource(svg: string): string | null {
    const trimmed = svg.trim();
    return trimmed.startsWith('<svg') ? `data:image/svg+xml;charset=utf-8,${encodeURIComponent(trimmed)}` : null;
}

function Pending({ state }: { state: TwoFactorState }) {
    const form = useForm({ code: '' });
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const qr = state.qr_svg ? qrSource(state.qr_svg) : null;

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        const code = form.data.code.replace(/\s+/g, '');
        if (!/^\d{6}$/.test(code)) {
            form.setError('code', 'Enter the six-digit code your app shows for Sokmo.');
            focusError();
            return;
        }
        form.transform(() => ({ code }));
        form.post('/settings/two-factor/confirm', {
            preserveScroll: true,
            onError: () => {
                form.reset('code');
                focusError();
            },
        });
    }

    return (
        <Card as="section" aria-labelledby="tfa-title">
            <TwoFactorHeader
                title="Set up an authenticator app"
                state={<StatusChip tone="info">not on yet</StatusChip>}
            />
            <div className="flex flex-wrap items-start gap-x-8 gap-y-6 px-4 pt-2 pb-4">
                <div className="flex min-w-0 flex-none flex-col items-center gap-2 max-sm:w-full">
                    {qr ? (
                        <img
                            src={qr}
                            width={200}
                            height={200}
                            alt="QR code to add Sokmo to your authenticator app"
                            className="size-[200px] rounded-md border border-line bg-white p-2 [image-rendering:pixelated]"
                        />
                    ) : (
                        <p className="max-w-60 text-center text-[12.5px] text-fg-muted">
                            The QR code couldn’t be drawn. Type the key instead.
                        </p>
                    )}
                    {state.otpauth_url && (
                        <a
                            href={state.otpauth_url}
                            className="min-h-10 content-center text-[12.5px] font-medium text-accent-fg hover:underline sm:hidden"
                        >
                            On this phone? Open it in your app
                        </a>
                    )}
                </div>
                <div className="flex min-w-0 flex-[999_1_380px] flex-col gap-4">
                    <ol className="flex flex-col gap-2 text-[12.5px]">
                        {[
                            'Open your authenticator app and add an account.',
                            'Scan the QR code, or type the setup key below.',
                            'Type the six-digit code it shows for Sokmo.',
                        ].map((step, index) => (
                            <li key={step} className="flex items-center gap-2.5">
                                <span
                                    aria-hidden="true"
                                    className="num grid size-[22px] shrink-0 place-items-center rounded-full border border-line-strong text-[11px] text-fg-muted"
                                >
                                    {index + 1}
                                </span>
                                {step}
                            </li>
                        ))}
                    </ol>
                    {state.secret && (
                        <div className="flex flex-col gap-1.5">
                            <span id="secret-label" className="lbl">
                                Setup key
                            </span>
                            <div className="flex flex-wrap items-center gap-2">
                                <code
                                    aria-labelledby="secret-label"
                                    className="min-w-0 flex-[1_1_240px] rounded-md border border-line bg-sunken px-3 py-[7px] font-mono text-[12.5px] leading-[18px] tracking-wider break-all text-fg"
                                >
                                    {groupSecret(state.secret)}
                                </code>
                                <CopyButton value={state.secret.replace(/\s+/g, '')} label="Copy key" />
                            </div>
                        </div>
                    )}
                    <form ref={formRef} onSubmit={submit} noValidate className="flex flex-col gap-3">
                        <Field
                            label="Code from your app"
                            hint="It changes every 30 seconds. Sign-in asks for codes only after this step."
                            error={form.errors.code}
                        >
                            {({ id, describedBy, invalid }) => (
                                <TextInput
                                    id={id}
                                    name="code"
                                    mono
                                    aria-describedby={describedBy}
                                    aria-invalid={invalid}
                                    value={form.data.code}
                                    onChange={(event) => {
                                        form.setData('code', event.target.value);
                                        if (form.errors.code) {
                                            form.clearErrors('code');
                                        }
                                    }}
                                    inputMode="numeric"
                                    autoComplete="one-time-code"
                                    pattern="[0-9 ]*"
                                    maxLength={7}
                                    className="max-w-44 tracking-[0.2em]"
                                />
                            )}
                        </Field>
                        <ActionBar>
                            <Button type="submit" icon="firewall" loading={form.processing} loadingText="Checking…">
                                Confirm and turn on
                            </Button>
                        </ActionBar>
                    </form>
                </div>
            </div>
        </Card>
    );
}

// ----------------------------------------------------------------- enabled

function Enabled({ state, hasPasskey }: { state: TwoFactorState; hasPasskey: boolean }) {
    const [open, setOpen] = useState(false);

    return (
        <Card as="section" aria-labelledby="tfa-title">
            <TwoFactorHeader state={<StatusChip tone="ok">on</StatusChip>} />
            <div className="divide-y divide-line">
                <div className="flex flex-wrap items-center gap-x-3 gap-y-2 px-4 pt-1 pb-3">
                    <span
                        aria-hidden="true"
                        className="grid size-7 shrink-0 place-items-center rounded-md bg-success-muted text-success-fg"
                    >
                        <Shield size={14} />
                    </span>
                    <p className="min-w-0 flex-[1_1_260px] text-[12.5px]">
                        You can use an authenticator code after your password.
                        {state.confirmed_at && (
                            <span className="text-fg-muted"> Turned on {formatDay(state.confirmed_at)}.</span>
                        )}
                    </p>
                </div>
                <div className="flex flex-wrap items-center justify-between gap-3 rounded-b-md px-4 py-3">
                    <p className="text-[12.5px] text-fg-muted">
                        {hasPasskey
                            ? 'Your passkeys will still work.'
                            : state.must_keep_factor
                              ? 'Add a passkey before removing this app.'
                              : 'Without this app, your password alone will sign you in.'}
                    </p>
                    <Button
                        variant="danger"
                        disabled={state.must_keep_factor && !hasPasskey}
                        onClick={() => setOpen(true)}
                        aria-haspopup="dialog"
                    >
                        Remove authenticator app
                    </Button>
                </div>
            </div>
            <DisableDialog hasPasskey={hasPasskey} open={open} onClose={() => setOpen(false)} />
        </Card>
    );
}

function DisableDialog({ open, onClose, hasPasskey }: { hasPasskey: boolean; open: boolean; onClose: () => void }) {
    const form = useForm({ password: '' });
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);

    function close() {
        form.reset();
        form.clearErrors();
        onClose();
    }

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        if (!form.data.password) {
            form.setError('password', 'Enter your password to turn it off.');
            focusError();
            return;
        }
        form.delete('/settings/two-factor', {
            preserveScroll: true,
            onSuccess: close,
            onError: () => {
                form.reset('password');
                focusError();
            },
        });
    }

    return (
        <Dialog
            open={open}
            onClose={close}
            locked={form.processing}
            icon="firewall"
            title="Remove authenticator app?"
            description={
                hasPasskey
                    ? 'Your passkeys will still work. Save the new recovery codes that replace your existing ones.'
                    : 'Your password alone will sign you in and your recovery codes will stop working.'
            }
        >
            <form ref={formRef} onSubmit={submit} noValidate className="flex flex-col gap-4">
                <Field label="Your password" error={form.errors.password}>
                    {({ id, describedBy, invalid }) => (
                        <TextInput
                            id={id}
                            type="password"
                            name="password"
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            value={form.data.password}
                            onChange={(event) => form.setData('password', event.target.value)}
                            autoComplete="current-password"
                            required
                        />
                    )}
                </Field>
                <ActionBar cancel={close} busy={form.processing} focusCancel>
                    <Button type="submit" variant="destructive" loading={form.processing} loadingText="Turning off…">
                        Turn it off
                    </Button>
                </ActionBar>
            </form>
        </Dialog>
    );
}

// ---------------------------------------------------------- recovery codes

function RecoveryCodes({ codes }: { codes: string[] }) {
    const headingRef = useRef<HTMLHeadingElement>(null);
    const [hidden, setHidden] = useState(false);
    const text = codes.join('\n');

    // Take the user straight to the codes: they are shown this once.
    useEffect(() => {
        headingRef.current?.focus();
    }, [text]);

    function download() {
        const blob = new Blob(
            [`Sokmo recovery codes\n${window.location.host}\n\n${text}\n\nEach code works once after your password.\n`],
            { type: 'text/plain' },
        );
        const url = URL.createObjectURL(blob);
        const link = document.createElement('a');
        link.href = url;
        link.download = 'sokmo-recovery-codes.txt';
        document.body.append(link);
        link.click();
        link.remove();
        window.setTimeout(() => URL.revokeObjectURL(url), 1000);
    }

    if (hidden) {
        return null;
    }

    return (
        <Card as="section" tone="attention" aria-labelledby="codes-title" className="ui-enter">
            <div className="flex flex-col gap-3 px-4 py-3.5">
                <div className="flex items-start gap-3">
                    <span
                        aria-hidden="true"
                        className="grid size-7 shrink-0 place-items-center rounded-md bg-attention-muted text-attention-fg"
                    >
                        <Check size={14} />
                    </span>
                    <div className="flex min-w-0 flex-col gap-0.5">
                        <h2
                            ref={headingRef}
                            tabIndex={-1}
                            id="codes-title"
                            className="w-fit text-title outline-offset-4"
                        >
                            Save these recovery codes now
                        </h2>
                        <p className="text-[12.5px] text-fg-2">
                            Each code works once after your password. These codes replace any previous set. Save them in
                            a safe place now.
                        </p>
                    </div>
                </div>
                <ul
                    aria-label="Recovery codes"
                    className="grid grid-cols-1 gap-x-4 gap-y-1 rounded-md border border-line bg-panel p-3 font-mono text-[12.5px] text-fg min-[380px]:grid-cols-2 sm:grid-cols-4"
                >
                    {codes.map((code) => (
                        <li key={code} className="px-1 py-0.5 select-all">
                            {code}
                        </li>
                    ))}
                </ul>
                <div className="flex flex-wrap justify-end gap-2">
                    <CopyButton value={text} label="Copy all codes" />
                    <Button variant="default" icon="backup" onClick={download}>
                        Download .txt
                    </Button>
                    <Button
                        variant="primary"
                        onClick={() => {
                            setHidden(true);
                            document.getElementById('main')?.focus();
                            notify('success', 'Recovery codes hidden. They won’t be shown again.');
                        }}
                    >
                        I saved them
                    </Button>
                </div>
            </div>
        </Card>
    );
}
