import { FormLayout } from '@/layouts/FormLayout';
import { NEXT_STEP, NextStep } from '@/components/FirstRun';
import { ActionBar } from '@/components/ActionBar';
import { Link, router, useForm, usePage } from '@inertiajs/react';
import { useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react';

import { CopyButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Passkeys } from '@/components/Passkeys';
import { RememberedDevices } from '@/components/RememberedDevices';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput } from '@/components/Field';
import { PasswordInput } from '@/components/PasswordInput';
import { Card, CardHeader } from '@/components/Card';
import { Banner, FormAlert } from '@/components/FormAlert';
import { SettingsLayout } from '@/layouts/SettingsLayout';
import { Check, Shield } from '@/components/icons';
import { StatusChip } from '@/components/SettingsNav';
import { Time } from '@/components/Time';
import { notify } from '@/components/Toast';
import { useFlash } from '@/hooks/useFlash';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { useNow } from '@/hooks/useNow';
import { plural } from '@/lib/format';
import type { SettingsSecurityPageProps, TwoFactorState } from '@/types/pages';

/** Few enough recovery codes left that it is time to make new ones. */
const LOW_CODES = 3;

/** After a new password from the panel's server (`sokmo-rescue --second-factor`). */
const REMOVED = 'Your passkeys and authenticator app were removed. Set up one of them again.';

/** The end of each setup that this tab saw. Going back in the browser brings old seconds, which must not count again. */
const ends = new Map<string, number>();

function setupEnd({ secret, setup_seconds_left }: TwoFactorState): number {
    if (!secret || setup_seconds_left === undefined) return Infinity;
    const end = ends.get(secret) ?? Date.now() + setup_seconds_left * 1000;
    ends.set(secret, end);
    return end;
}

export default function SettingsSecurity({ two_factor, passkeys, devices }: SettingsSecurityPageProps) {
    const totp = two_factor.totp ?? two_factor.enabled;
    const codes = useFlash().recovery_codes?.join('\n') ?? null;
    /** The codes that somebody saved. Others can come later on the same page. */
    const [saved, setSaved] = useState<string | null>(null);
    const showCodes = codes !== null && codes !== saved;
    /** The setup was asked for here, not found half done on opening the page. */
    const [started, setStarted] = useState(false);
    const now = useNow(1000, two_factor.pending);
    const ended = two_factor.pending && now >= setupEnd(two_factor);

    // The button that was pressed is gone. Reading goes on with the next step, when there is one.
    useEffect(() => {
        if (saved) (document.getElementById(NEXT_STEP) ?? document.getElementById('main'))?.focus();
    }, [saved]);

    return (
        <SettingsLayout title="Security" description="Manage sign-in and recovery for your account.">
            <FormLayout
                asideAt="2xl"
                aside={
                    <>
                        <RecoveryCodesLeft state={two_factor} />
                        {!two_factor.required && <Password />}
                    </>
                }
            >
                {two_factor.required && (
                    <Banner tone="warning" title="Turn on two-factor sign-in to keep using Sokmo" guide="two-factor">
                        {two_factor.removed
                            ? REMOVED
                            : 'Add a passkey or set up an authenticator app. Owners and admins need a second factor to manage servers and team access.'}
                    </Banner>
                )}
                {two_factor.removed && !two_factor.required && <Banner tone="info">{REMOVED}</Banner>}

                {showCodes ? (
                    <RecoveryCodes text={codes} onSaved={() => setSaved(codes)} />
                ) : (
                    <NextStep after="security" />
                )}

                <Passkeys keys={passkeys} keepLast={Boolean(two_factor.must_keep_factor && !totp)} />
                {totp ? (
                    <Enabled state={two_factor} hasPasskey={passkeys.length > 0} />
                ) : two_factor.pending && !ended ? (
                    <Pending key={two_factor.secret} state={two_factor} takesFocus={started} />
                ) : (
                    <Off
                        state={ended ? 'ended' : two_factor.paused ? 'paused' : 'off'}
                        onStart={() => setStarted(true)}
                    />
                )}
                <RememberedDevices devices={devices} />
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
                                : `Only ${plural(left, 'code')} left. Keep a spare passkey for backup.`}
                        </Banner>
                    )}
                </div>
            ) : (
                <NotReported>Recovery codes come with two-factor sign-in. Turn it on to get them.</NotReported>
            )}
        </Card>
    );
}

function Password() {
    return (
        <Card as="section" aria-labelledby="password-title">
            <CardHeader id="password-title" title="Password" icon="https" />
            <div className="grid gap-0.5 px-4 pb-4 text-ui text-accent-fg">
                <Link className="min-h-6 content-center hover:underline" href="/settings/profile#password">
                    Change password
                </Link>
                <Link className="min-h-6 content-center hover:underline" href="/settings/profile">
                    View profile and session activity
                </Link>
            </div>
        </Card>
    );
}

// --------------------------------------------------------------------- off

const START = { off: 'Set up an authenticator app', paused: 'Continue setup', ended: 'Start again' };

function Off({ state, onStart }: { state: keyof typeof START; onStart: () => void }) {
    const errors = (usePage().props.errors ?? {}) as Record<string, string | undefined>;
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);

    function start() {
        router.post(
            state === 'paused' ? '/settings/two-factor/continue' : '/settings/two-factor',
            {},
            {
                preserveScroll: true,
                onStart: () => {
                    setBusy(true);
                    setError(null);
                    onStart();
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
                {state === 'paused' ? (
                    <Banner role="status" title="Your setup still waits" className="w-full">
                        Confirm it’s you to see its QR code again.
                    </Banner>
                ) : state === 'ended' ? (
                    <Banner role="status" title="The setup ended" className="w-full">
                        A setup waits 15 minutes for its first code. If your app shows Sokmo already, delete it there
                        and scan the new QR code.
                    </Banner>
                ) : (
                    <p className="max-w-2xl text-[12.5px] leading-relaxed text-fg-muted">
                        Turn it on and sign-in asks for a six-digit code from an authenticator app (1Password, Google
                        Authenticator, Authy, or any TOTP app) after your password.
                    </p>
                )}
                <FormAlert title="Couldn’t start the setup" messages={[error, errors.code]} className="w-full" />
                <ActionBar>
                    <Button icon="firewall" onClick={start} loading={busy} loadingText="Starting">
                        {START[state]}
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

function Pending({ state, takesFocus }: { state: TwoFactorState; takesFocus: boolean }) {
    const form = useForm({ code: '' });
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const qr = state.qr_svg ? qrSource(state.qr_svg) : null;

    // The button that was pressed is gone. The heading comes before the QR code; the field would
    // open a phone's keyboard over it.
    useEffect(() => {
        const title = takesFocus ? document.getElementById('tfa-title') : null;
        if (!title) return;
        title.tabIndex = -1;
        title.focus();
        // Once, when the setup appears.
    }, []);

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
                            <Button type="submit" icon="firewall" loading={form.processing} loadingText="Checking">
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
                            <span className="text-fg-muted">
                                {' '}
                                Turned on <Time at={state.confirmed_at} mode="day" />.
                            </span>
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
                        <PasswordInput
                            id={id}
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
                    <Button type="submit" variant="destructive" loading={form.processing} loadingText="Turning off">
                        Turn it off
                    </Button>
                </ActionBar>
            </form>
        </Dialog>
    );
}

// ---------------------------------------------------------- recovery codes

/** `text` has one code in each line. */
function RecoveryCodes({ text, onSaved }: { text: string; onSaved: () => void }) {
    const headingRef = useRef<HTMLHeadingElement>(null);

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
                    {text.split('\n').map((code) => (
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
                            onSaved();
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
