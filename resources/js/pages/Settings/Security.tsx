import { router, useForm, usePage } from '@inertiajs/react';
import { useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react';

import { CopyButton } from '@/components/Actions';
import { Badge } from '@/components/Badge';
import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput } from '@/components/Field';
import { Card, CardHeader } from '@/components/Card';
import { Banner, FormAlert } from '@/components/FormAlert';
import { Icon } from '@/components/Icon';
import { PageHeader } from '@/components/PageHeader';
import { SettingsNav } from '@/components/SettingsNav';
import { notify } from '@/components/Toast';
import { useFlash } from '@/hooks/useFlash';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { formatDateTime } from '@/lib/format';
import type { SettingsSecurityPageProps, TwoFactorState } from '@/types/pages';

/** Few enough recovery codes left that it is time to make new ones. */
const LOW_CODES = 3;

export default function SettingsSecurity({ two_factor }: SettingsSecurityPageProps) {
    const { recovery_codes } = useFlash();

    return (
        <>
            <PageHeader
                icon="firewall"
                crumbs={[{ label: 'Settings' }, { label: 'Security' }]}
                title="Security"
                description="Sokmo holds the keys to your servers. A code from your phone on top of the password keeps a leaked password from being enough."
            />
            <SettingsNav />

            {recovery_codes && <RecoveryCodes codes={recovery_codes} />}

            {two_factor.enabled ? (
                <Enabled state={two_factor} />
            ) : two_factor.pending ? (
                <Pending state={two_factor} />
            ) : (
                <Off />
            )}
        </>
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
            <TwoFactorHeader state={<Badge tone="warn">Off</Badge>} />
            <div className="flex flex-col items-start gap-3 p-4">
                <p className="max-w-2xl text-sm leading-relaxed text-fg-muted">
                    Turn it on and sign-in asks for a six-digit code from an authenticator app (1Password, Google
                    Authenticator, Authy, or any TOTP app) after your password.
                </p>
                <FormAlert title="Couldn’t start the setup" messages={[error, errors.code]} className="w-full" />
                <Button icon="firewall" onClick={start} loading={busy} loadingText="Starting…">
                    Turn on two-factor sign-in
                </Button>
            </div>
        </Card>
    );
}

/** The box header shared by every two-factor state. */
function TwoFactorHeader({ title = 'Two-factor sign-in', state }: { title?: string; state: ReactNode }) {
    return (
        <CardHeader id="tfa-title" title={title}>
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
            <TwoFactorHeader title="Set up two-factor sign-in" state={<Badge tone="warn">Not on yet</Badge>} />
            <div className="flex flex-wrap items-start gap-x-8 gap-y-6 p-4">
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
                        <p className="max-w-60 text-center text-sm text-fg-muted">
                            The QR code couldn’t be drawn. Type the key instead.
                        </p>
                    )}
                    {state.otpauth_url && (
                        <a
                            href={state.otpauth_url}
                            className="min-h-10 content-center text-sm font-medium text-accent-fg hover:underline sm:hidden"
                        >
                            On this phone? Open it in your app
                        </a>
                    )}
                </div>
                <div className="flex min-w-0 flex-[999_1_380px] flex-col gap-4">
                    <ol className="flex list-decimal flex-col gap-1.5 pl-5 text-sm marker:text-fg-muted">
                        <li>Open your authenticator app and add an account.</li>
                        <li>Scan the QR code, or type the setup key below.</li>
                        <li>Type the six-digit code it shows for Sokmo.</li>
                    </ol>
                    {state.secret && (
                        <div className="flex flex-col gap-1.5">
                            <span id="secret-label" className="text-sm font-semibold">
                                Setup key
                            </span>
                            <div className="flex flex-wrap items-center gap-2">
                                <code
                                    aria-labelledby="secret-label"
                                    className="min-w-0 flex-[1_1_240px] rounded-md border border-line bg-subtle px-3 py-1.5 font-mono text-[13px] leading-5 tracking-wider break-all"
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
                        <Button
                            type="submit"
                            icon="firewall"
                            loading={form.processing}
                            loadingText="Checking…"
                            className="self-start"
                        >
                            Confirm and turn on
                        </Button>
                    </form>
                </div>
            </div>
        </Card>
    );
}

// ----------------------------------------------------------------- enabled

function Enabled({ state }: { state: TwoFactorState }) {
    const [open, setOpen] = useState(false);
    const low = state.recovery_codes_left <= LOW_CODES;

    return (
        <Card as="section" aria-labelledby="tfa-title">
            <TwoFactorHeader state={<Badge tone="ok">On</Badge>} />
            <div className="divide-y divide-line-muted">
                <div className="flex flex-wrap items-center gap-x-4 gap-y-2 px-4 py-3">
                    <Icon name="firewall" size={16} className="text-success-fg" />
                    <p className="min-w-0 flex-[1_1_260px] text-sm">
                        Sign-in asks for a code from your authenticator app after the password.
                        {state.confirmed_at && (
                            <span className="text-fg-muted"> Turned on {formatDateTime(state.confirmed_at)}.</span>
                        )}
                    </p>
                </div>
                <div className="flex flex-wrap items-center gap-x-4 gap-y-2 px-4 py-3">
                    <Icon name="ssh-key" size={16} className={low ? 'text-attention-fg' : 'text-fg-muted'} />
                    <p className="nums min-w-0 flex-[1_1_260px] text-sm">
                        {state.recovery_codes_left === 1
                            ? '1 recovery code left.'
                            : `${state.recovery_codes_left} recovery codes left.`}
                    </p>
                </div>
                {low && (
                    <div className="p-3">
                        <Banner tone="warning">
                            Few recovery codes left. To get a fresh set, turn two-factor sign-in off and on again, then
                            save the new codes.
                        </Banner>
                    </div>
                )}
                <div className="flex flex-wrap items-center justify-between gap-3 rounded-b-md px-4 py-3">
                    <p className="text-sm text-fg-muted">Turning it off makes your password enough to sign in.</p>
                    <Button variant="danger" onClick={() => setOpen(true)} aria-haspopup="dialog">
                        Turn off two-factor sign-in
                    </Button>
                </div>
            </div>
            <DisableDialog open={open} onClose={() => setOpen(false)} />
        </Card>
    );
}

function DisableDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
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
            title="Turn off two-factor sign-in?"
            description="After this, your password alone signs you in. Your recovery codes stop working too."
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
                            data-autofocus
                            required
                        />
                    )}
                </Field>
                <div className="flex flex-wrap justify-end gap-2">
                    <Button variant="default" onClick={close} disabled={form.processing}>
                        Keep it on
                    </Button>
                    <Button type="submit" variant="danger" loading={form.processing} loadingText="Turning off…">
                        Turn it off
                    </Button>
                </div>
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
            [
                `Sokmo recovery codes\n${window.location.host}\n\n${text}\n\nEach code signs you in once, without your authenticator app.\n`,
            ],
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
        <Card as="section" tone="attention" aria-labelledby="codes-title" className="motion-safe:animate-enter">
            <div className="flex flex-col gap-3 p-4">
                <div className="flex items-start gap-2.5">
                    <Icon name="ssh-key" size={16} className="mt-0.5 text-attention-fg" />
                    <div className="flex min-w-0 flex-col gap-0.5">
                        <h2
                            ref={headingRef}
                            tabIndex={-1}
                            id="codes-title"
                            className="w-fit text-sm font-semibold outline-offset-4"
                        >
                            Save these recovery codes now
                        </h2>
                        <p className="text-sm text-fg">
                            They are shown only this once. If you lose your phone, each code signs you in one time. Keep
                            them in a password manager, not next to your phone.
                        </p>
                    </div>
                </div>
                <ul
                    aria-label="Recovery codes"
                    className="grid grid-cols-1 gap-x-4 gap-y-1 rounded-md border border-line bg-canvas p-3 font-mono text-sm min-[380px]:grid-cols-2 sm:grid-cols-4"
                >
                    {codes.map((code) => (
                        <li key={code} className="px-1 py-0.5 select-all">
                            {code}
                        </li>
                    ))}
                </ul>
                <div className="flex flex-wrap gap-2">
                    <CopyButton value={text} label="Copy all codes" />
                    <Button variant="default" icon="backup" onClick={download}>
                        Download .txt
                    </Button>
                    <Button
                        variant="default"
                        onClick={() => {
                            setHidden(true);
                            document.getElementById('main')?.focus();
                            notify('success', 'Recovery codes hidden. They won’t be shown again.');
                        }}
                        className="sm:ml-auto"
                    >
                        I saved them
                    </Button>
                </div>
            </div>
        </Card>
    );
}
