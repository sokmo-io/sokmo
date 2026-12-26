import { Link, router, useForm, usePage } from '@inertiajs/react';
import { useEffect, useRef, useState } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { AuthFrame } from '@/components/AuthFrame';
import { Banner } from '@/components/FormAlert';
import { Button } from '@/components/Button';
import { CodeInput, EMPTY_CODE } from '@/components/CodeInput';
import { Field, TextInput } from '@/components/Field';
import { Icon } from '@/components/Icon';
import { Check, Minus } from '@/components/icons';
import { PasswordInput } from '@/components/PasswordInput';
import { EmptyArt } from '@/components/illustrations';
import { Time } from '@/components/Time';
import { useFlash } from '@/hooks/useFlash';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { cn } from '@/lib/cn';
import { initials } from '@/lib/format';
import { aRole, roles } from '@/lib/roles';
import type { InvitationPageProps, OpenInvitation } from '@/types/pages';

/** The link carries its token after the `#`, which browsers never send. */
const tokenInAddress = () => (typeof location === 'undefined' ? '' : location.hash.slice(1));

export default function Invitation({ invitation }: InvitationPageProps) {
    const [opening, setOpening] = useState(() => tokenInAddress() !== '');

    useEffect(() => {
        function open() {
            const token = tokenInAddress();
            if (!token) return;
            history.replaceState(history.state, '', location.pathname);
            setOpening(true);
            router.post('/invitation/link', { token }, { replace: true, onFinish: () => setOpening(false) });
        }
        open();
        window.addEventListener('hashchange', open);
        return () => window.removeEventListener('hashchange', open);
    }, []);

    if (opening) {
        return (
            <AuthFrame>
                <p role="status" className="text-center text-[13px] text-fg-muted">
                    Opening your invitation…
                </p>
            </AuthFrame>
        );
    }
    if (!invitation) {
        return (
            <AuthFrame aside={false} panel={false}>
                <section className="flex flex-col items-center gap-5 text-center">
                    <EmptyArt name="not-found" />
                    <div className="flex max-w-[44ch] flex-col gap-1.5">
                        <h1 className="text-[21px] leading-snug font-semibold tracking-[-0.015em] text-balance text-fg">
                            This invitation link does not work
                        </h1>
                        <p className="text-[13px] leading-relaxed text-pretty text-fg-muted">
                            Links work once and end after 7 days. Ask the person who invited you for a new one.
                        </p>
                    </div>
                    <Button href="/">Open Sokmo</Button>
                </section>
            </AuthFrame>
        );
    }
    return (
        <AuthFrame beside={<Invited invitation={invitation} />}>
            <Next invitation={invitation} />
        </AuthFrame>
    );
}

function Next({ invitation }: { invitation: OpenInvitation }) {
    const { success } = useFlash();
    return (
        <>
            {success && (
                <div className="mb-6">
                    <Banner tone="info" role="status">
                        {success}
                    </Banner>
                </div>
            )}
            <Step invitation={invitation} />
        </>
    );
}

function Step({ invitation }: { invitation: OpenInvitation }) {
    switch (invitation.next) {
        case 'join':
            return (
                <>
                    <InvitedOnPhone invitation={invitation} />
                    <div className="flex flex-col gap-6">
                        <h1 className="hidden text-center text-display [overflow-wrap:anywhere] text-balance lg:block">
                            Join {invitation.team}
                        </h1>
                        <Go
                            label="Join team"
                            busyLabel="Joining"
                            visit={(done) => router.post('/invitation', {}, done)}
                        />
                    </div>
                </>
            );
        case 'switch_account':
            return <WrongAccount invitation={invitation} />;
        case 'account':
            return (
                <>
                    <InvitedOnPhone invitation={invitation} />
                    <div className="flex flex-col gap-6">
                        {invitation.sends_code && <Steps at={1} invitation={invitation} />}
                        <h1 className="hidden text-center text-display lg:block">Create your account</h1>
                        <NewAccount key={invitation.id} invitation={invitation} />
                    </div>
                </>
            );
        case 'code':
            return <Code key={invitation.waiting} invitation={invitation} />;
        case 'has_account':
            return <HasAccount invitation={invitation} />;
    }
}

function Marks({ invitation, large = false }: { invitation: OpenInvitation; large?: boolean }) {
    const size = large ? 'size-14 text-[17px]' : 'size-11 text-[15px]';
    return (
        <div aria-hidden="true" className="flex items-center">
            <span
                className={cn(
                    'grid shrink-0 place-items-center rounded-full border border-line bg-control font-semibold text-fg',
                    size,
                )}
            >
                {initials(invitation.invited_by)}
            </span>
            <span className="mx-2.5 w-8 border-t-2 border-dashed border-line-strong" />
            <span
                className={cn(
                    'grid shrink-0 place-items-center rounded-xl bg-accent-fg font-semibold text-canvas',
                    size,
                )}
            >
                {initials(invitation.team)}
            </span>
        </div>
    );
}

/** Beside the form on wide screens. */
function Invited({ invitation }: { invitation: OpenInvitation }) {
    return (
        <div className="flex max-w-[26rem] flex-col">
            <Marks invitation={invitation} large />
            <p className="mt-7 text-[34px] leading-10 font-semibold tracking-[-0.025em] text-balance text-fg [overflow-wrap:anywhere]">
                {invitation.invited_by} invited you to {invitation.team}
            </p>
            <p className="mt-9 text-[13px] font-medium text-fg-muted">As {aRole(invitation.role)} you can</p>
            <ul className="mt-3.5 flex flex-col gap-3">
                {invitation.can.map((line) => (
                    <li key={line} className="flex items-center gap-3 text-[14px] text-fg">
                        <Icon name={Check} size={14} className="shrink-0 text-accent-fg" />
                        {line}
                    </li>
                ))}
            </ul>
            <p className="mt-9 text-[12px] text-fg-subtle">
                <Time prefix="The invitation ends on " at={invitation.expires_at} mode="datetime" />
            </p>
        </div>
    );
}

/** The same above the form, where nothing stands beside it. */
function InvitedOnPhone({ invitation }: { invitation: OpenInvitation }) {
    return (
        <div className="mb-7 flex flex-col items-center gap-3.5 text-center lg:hidden">
            <Marks invitation={invitation} />
            <h1 className="text-[21px] leading-[27px] font-semibold tracking-[-0.02em] text-balance text-fg [overflow-wrap:anywhere]">
                {invitation.invited_by} invited you to {invitation.team}
            </h1>
            <p className="text-[12.5px] leading-relaxed text-pretty text-fg-muted">
                You join as {aRole(invitation.role)}. {roles[invitation.role]}
            </p>
        </div>
    );
}

function Steps({ at, invitation }: { at: 1 | 2; invitation: OpenInvitation }) {
    const [busy, setBusy] = useState(false);
    return (
        <ol className="flex items-center justify-center gap-2 text-[12px]">
            {['Your account', 'Your email'].map((name, index) => {
                const step = index + 1;
                const mark = (
                    <>
                        <span
                            className={cn(
                                'grid size-5 shrink-0 place-items-center rounded-full border',
                                step < at && 'border-accent-line bg-accent-muted text-accent-fg',
                                step === at && 'border-accent-line text-accent-fg',
                                step > at && 'border-line text-fg-subtle',
                            )}
                        >
                            {step < at ? <Icon name={Check} size={12} /> : step}
                        </span>
                        <span className={step === at ? 'font-medium text-fg' : 'text-fg-muted'}>{name}</span>
                    </>
                );
                return (
                    <li key={name} aria-current={step === at ? 'step' : undefined} className="flex items-center gap-2">
                        {index > 0 && <span aria-hidden="true" className="h-px w-6 bg-line" />}
                        {step < at ? (
                            <button
                                type="button"
                                aria-label="Back to your account"
                                disabled={busy}
                                className="-m-1.5 flex items-center gap-2 rounded-md p-1.5 hover:bg-control"
                                onClick={() =>
                                    router.delete('/invitation/account', {
                                        data: { waiting: invitation.waiting },
                                        onStart: () => setBusy(true),
                                        onFinish: () => setBusy(false),
                                    })
                                }
                            >
                                {mark}
                            </button>
                        ) : (
                            mark
                        )}
                    </li>
                );
            })}
        </ol>
    );
}

function Code({ invitation }: { invitation: OpenInvitation }) {
    const [digits, setDigits] = useState(EMPTY_CODE);
    const [error, setError] = useState<string>();
    const [sending, setSending] = useState(false);
    const inputs = useRef<Array<HTMLInputElement | null>>([]);
    const form = useForm({ code: '' });

    function join(code: string) {
        if (form.processing || sending) return;
        if (code.length !== 6) {
            setError('Enter all six digits.');
            inputs.current[digits.indexOf('')]?.focus();
            return;
        }
        form.transform(() => ({ code, waiting: invitation.waiting }));
        form.put('/invitation/account', {
            onError: (errors) => {
                setError(errors.code);
                setDigits(EMPTY_CODE);
                inputs.current[0]?.focus();
            },
        });
    }

    function sendAgain() {
        router.post(
            '/invitation/code',
            { waiting: invitation.waiting },
            {
                onStart: () => setSending(true),
                onFinish: () => setSending(false),
                onError: (errors) => setError(errors.email),
            },
        );
    }

    return (
        <div className="flex flex-col gap-6">
            <Steps at={2} invitation={invitation} />
            <div className="flex flex-col gap-2 text-center">
                <h1 id="code-title" className="text-display">
                    Enter the code we sent
                </h1>
                <p className="text-[13px] leading-relaxed text-pretty text-fg-muted [overflow-wrap:anywhere]">
                    It is in an email to <strong className="font-medium text-fg">{invitation.email}</strong> and works
                    for 10 minutes.
                </p>
            </div>
            <form
                noValidate
                aria-labelledby="code-title"
                className="flex flex-col gap-4"
                onSubmit={(event) => {
                    event.preventDefault();
                    join(digits.join(''));
                }}
            >
                <div className="flex flex-col gap-2">
                    <CodeInput
                        label="Code from the email"
                        digits={digits}
                        inputs={inputs}
                        invalid={Boolean(error)}
                        describedBy={error ? 'code-error' : undefined}
                        readOnly={form.processing}
                        onDigits={(next) => {
                            setError(undefined);
                            setDigits(next);
                        }}
                        onComplete={join}
                    />
                    {error && (
                        <p id="code-error" role="alert" className="text-xs text-danger-fg">
                            {error}
                        </p>
                    )}
                </div>
                <ActionBar>
                    <Button type="submit" loading={form.processing} loadingText="Joining">
                        Join team
                    </Button>
                </ActionBar>
            </form>
            <p className="text-center text-[12.5px] text-pretty text-fg-muted">
                No email? Look in spam, or{' '}
                <button
                    type="button"
                    disabled={sending}
                    className="rounded-sm font-medium text-fg underline underline-offset-2 disabled:text-fg-muted"
                    onClick={sendAgain}
                >
                    {sending ? 'sending a new code' : 'send a new code'}
                </button>
            </p>
        </div>
    );
}

/** The code was right, but somebody made an account for this address before without showing that it is theirs. */
function HasAccount({ invitation }: { invitation: OpenInvitation }) {
    return (
        <div className="flex flex-col gap-6">
            <div className="flex flex-col gap-1.5 text-center [overflow-wrap:anywhere]">
                <h1 className="text-display text-balance">You already have an account</h1>
                <p className="text-[13px] leading-relaxed text-pretty text-fg-muted">
                    Sign in to <strong className="font-medium text-fg">{invitation.email}</strong> with the password you
                    had. Then you join {invitation.team}.
                </p>
            </div>
            <ActionBar>
                <Button href="/login" variant="primary">
                    Sign in
                </Button>
            </ActionBar>
            <section className="flex flex-col gap-3 border-t border-line pt-5">
                <h2 className="text-[13px] font-medium text-fg">Can’t sign in, or was it not you?</h2>
                <p className="text-[12.5px] leading-relaxed text-pretty text-fg-muted">
                    Start over with the name and password you just typed. The account stays in its teams, is signed out
                    everywhere, and loses:
                </p>
                <ul className="mb-1 flex flex-col gap-2 text-[12.5px] text-fg-2">
                    {['SSH keys and passkeys', 'Access tokens and connected apps', 'Two-factor sign-in'].map((line) => (
                        <li key={line} className="flex items-center gap-2.5">
                            <Icon name={Minus} size={14} className="shrink-0 text-fg-muted" />
                            {line}
                        </li>
                    ))}
                </ul>
                <Go
                    label="Start over"
                    busyLabel="Starting over"
                    variant="danger"
                    visit={(done) => router.post('/invitation/replacement', { waiting: invitation.waiting }, done)}
                />
            </section>
        </div>
    );
}

function WrongAccount({ invitation }: { invitation: OpenInvitation }) {
    const { auth } = usePage().props;
    return (
        <div className="flex flex-col gap-6">
            <div className="flex flex-col gap-1.5 text-center [overflow-wrap:anywhere]">
                <h1 className="text-display text-balance">This invitation is for another account</h1>
                <p className="text-[12.5px] leading-relaxed text-pretty text-fg-muted">
                    {invitation.invited_by} invited <strong className="font-medium text-fg">{invitation.email}</strong>{' '}
                    to {invitation.team} as {aRole(invitation.role)}. You are signed in as{' '}
                    <strong className="font-medium text-fg">{auth.user?.email}</strong>.
                </p>
            </div>
            <Go
                label="Sign out and continue"
                busyLabel="Signing out"
                visit={(done) => router.delete('/invitation/session', done)}
            />
            <Button href="/" variant="invisible" className="self-center">
                Stay signed in
            </Button>
        </div>
    );
}

function Go({
    label,
    busyLabel,
    variant,
    visit,
}: {
    label: string;
    variant?: 'danger';
    busyLabel: string;
    visit: (options: { onStart: () => void; onFinish: () => void }) => void;
}) {
    const [busy, setBusy] = useState(false);
    return (
        <ActionBar>
            <Button
                variant={variant}
                loading={busy}
                loadingText={busyLabel}
                onClick={() => visit({ onStart: () => setBusy(true), onFinish: () => setBusy(false) })}
            >
                {label}
            </Button>
        </ActionBar>
    );
}

function NewAccount({ invitation }: { invitation: OpenInvitation }) {
    const form = useForm({ name: '', password: '', password_confirmation: '' });
    // Sokmo refuses the address when too many codes went to it.
    const refused = (form.errors as Partial<Record<'email', string>>).email;
    const ref = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(ref, form.errors);
    return (
        <form
            ref={ref}
            noValidate
            aria-label="Create your account"
            className="flex flex-col gap-4"
            onSubmit={(event) => {
                event.preventDefault();
                form.transform((data) => ({ ...data, invitation: invitation.id }));
                form.post('/invitation/account', {
                    onError: focusError,
                    onFinish: () => form.reset('password', 'password_confirmation'),
                });
            }}
        >
            <Field label="Email" error={refused}>
                {({ id, describedBy, invalid }) => (
                    <TextInput
                        id={id}
                        type="email"
                        aria-describedby={describedBy}
                        aria-invalid={invalid}
                        value={invitation.email}
                        readOnly
                        autoComplete="username"
                        className="text-fg-muted"
                    />
                )}
            </Field>
            <Field label="Your name" error={form.errors.name}>
                {({ id, describedBy, invalid }) => (
                    <TextInput
                        id={id}
                        name="name"
                        aria-describedby={describedBy}
                        aria-invalid={invalid}
                        value={form.data.name}
                        onChange={(event) => form.setData('name', event.target.value)}
                        autoComplete="name"
                        required
                    />
                )}
            </Field>
            <Field label="Password (at least 12 characters)" error={form.errors.password}>
                {({ id, describedBy, invalid }) => (
                    <PasswordInput
                        id={id}
                        name="password"
                        aria-describedby={describedBy}
                        aria-invalid={invalid}
                        value={form.data.password}
                        onChange={(event) => form.setData('password', event.target.value)}
                        autoComplete="new-password"
                        required
                    />
                )}
            </Field>
            <Field label="Confirm password">
                {({ id }) => (
                    <PasswordInput
                        id={id}
                        name="password_confirmation"
                        what="confirmed password"
                        value={form.data.password_confirmation}
                        onChange={(event) => form.setData('password_confirmation', event.target.value)}
                        autoComplete="new-password"
                        required
                    />
                )}
            </Field>
            <ActionBar>
                <Button
                    type="submit"
                    loading={form.processing}
                    loadingText={invitation.sends_code ? 'Sending the code' : 'Joining'}
                >
                    {invitation.sends_code ? 'Continue' : 'Create account and join'}
                </Button>
            </ActionBar>
            <div className="flex flex-col gap-2 text-center text-[12.5px] text-fg-muted">
                {invitation.sends_code && <p>Next, Sokmo sends a code to this address.</p>}
                <p>
                    Already have an account?{' '}
                    <Link href="/login" className="font-medium text-fg underline underline-offset-2">
                        Sign in
                    </Link>
                </p>
            </div>
        </form>
    );
}
