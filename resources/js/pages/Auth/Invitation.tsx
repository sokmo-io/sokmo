import { router, useForm, usePage } from '@inertiajs/react';
import { useEffect, useRef, useState, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { AuthFrame } from '@/components/AuthFrame';
import { Button } from '@/components/Button';
import { Field, TextInput } from '@/components/Field';
import { PasswordInput } from '@/components/PasswordInput';
import { EmptyArt } from '@/components/illustrations';
import { Time } from '@/components/Time';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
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
                        <h1 className="text-[18px] leading-snug font-semibold tracking-[-0.015em] text-balance text-fg">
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
        <AuthFrame>
            <Steps invitation={invitation} />
        </AuthFrame>
    );
}

function Steps({ invitation }: { invitation: OpenInvitation }) {
    switch (invitation.next) {
        case 'join':
            return (
                <Intro invitation={invitation}>
                    <Go label="Join team" busyLabel="Joining" visit={(done) => router.post('/invitation', {}, done)} />
                </Intro>
            );
        case 'switch_account':
            return <WrongAccount invitation={invitation} />;
        case 'sign_in':
            return (
                <Intro invitation={invitation}>
                    <p className="text-center text-[12.5px] text-fg-muted [overflow-wrap:anywhere]">
                        Sign in as <strong className="font-medium text-fg">{invitation.email}</strong> first. You come
                        back here after that.
                    </p>
                    <ActionBar>
                        <Button href="/login">Sign in</Button>
                    </ActionBar>
                </Intro>
            );
        case 'register':
            return (
                <Intro invitation={invitation}>
                    <NewAccount email={invitation.email} />
                </Intro>
            );
    }
}

function Intro({ invitation, children }: { invitation: OpenInvitation; children: ReactNode }) {
    return (
        <div className="flex flex-col gap-6">
            <div className="flex flex-col gap-1.5 text-center [overflow-wrap:anywhere]">
                <h1 className="text-display text-balance">Join {invitation.team}</h1>
                <p className="text-[12.5px] leading-relaxed text-pretty text-fg-muted">
                    {invitation.invited_by} invited you as {aRole(invitation.role)}. {roles[invitation.role]}
                </p>
                <p className="text-[12px] text-fg-subtle">
                    <Time prefix="The invitation ends " at={invitation.expires_at} mode="datetime" />
                </p>
            </div>
            {children}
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
    visit,
}: {
    label: string;
    busyLabel: string;
    visit: (options: { onStart: () => void; onFinish: () => void }) => void;
}) {
    const [busy, setBusy] = useState(false);
    return (
        <ActionBar>
            <Button
                loading={busy}
                loadingText={busyLabel}
                onClick={() => visit({ onStart: () => setBusy(true), onFinish: () => setBusy(false) })}
            >
                {label}
            </Button>
        </ActionBar>
    );
}

function NewAccount({ email }: { email: string }) {
    const form = useForm({ name: '', password: '', password_confirmation: '' });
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
                form.post('/invitation/account', {
                    onError: focusError,
                    onFinish: () => form.reset('password', 'password_confirmation'),
                });
            }}
        >
            <Field label="Email">
                {({ id }) => (
                    <TextInput
                        id={id}
                        type="email"
                        value={email}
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
                <Button type="submit" loading={form.processing} loadingText="Joining">
                    Create account and join
                </Button>
            </ActionBar>
        </form>
    );
}
