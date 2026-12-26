import { router, useForm } from '@inertiajs/react';
import { useEffect, useRef, useState } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { AuthFrame } from '@/components/AuthFrame';
import { Button } from '@/components/Button';
import { CommandBox } from '@/components/CommandBox';
import { Field } from '@/components/Field';
import { Banner, FormAlert } from '@/components/FormAlert';
import { PasswordInput } from '@/components/PasswordInput';
import { EmptyArt } from '@/components/illustrations';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import type { OpenRescue, RescuePageProps } from '@/types/pages';

/** The link carries its secret after the `#`, which browsers never send. */
const secretInAddress = () => (typeof location === 'undefined' ? '' : location.hash.slice(1));

export default function Rescue({ rescue, errors }: RescuePageProps) {
    const [opening, setOpening] = useState(() => secretInAddress() !== '');

    useEffect(() => {
        function open() {
            const token = secretInAddress();
            if (!token) return;
            history.replaceState(history.state, '', location.pathname);
            setOpening(true);
            router.post('/rescue/link', { token }, { replace: true, onFinish: () => setOpening(false) });
        }
        open();
        window.addEventListener('hashchange', open);
        return () => window.removeEventListener('hashchange', open);
    }, []);

    if (opening) {
        return (
            <AuthFrame features={false}>
                <p role="status" className="text-center text-[13px] text-fg-muted">
                    Opening your link…
                </p>
            </AuthFrame>
        );
    }
    return (
        <AuthFrame features={false}>
            <FormAlert messages={[errors?.rescue]} className="mb-5" />
            {rescue ? <NewPassword key={rescue.id} rescue={rescue} /> : <Over />}
        </AuthFrame>
    );
}

function Over() {
    return (
        <section className="flex flex-col gap-5">
            <div className="flex flex-col items-center gap-2 text-center">
                <div className="mb-2">
                    <EmptyArt name="not-found" />
                </div>
                <h1 className="text-display text-balance">This link no longer works</h1>
                <p className="text-[13px] leading-relaxed text-pretty text-fg-muted">
                    A link works once, for 15 minutes. Run the command again on the panel’s server for a new one.
                </p>
            </div>
            <CommandBox value="sudo sokmo-rescue you@example.com" label="Copy the command" />
            <Button variant="default" href="/login">
                Back to sign in
            </Button>
        </section>
    );
}

function NewPassword({ rescue }: { rescue: OpenRescue }) {
    const form = useForm({ rescue: rescue.id, password: '', password_confirmation: '' });
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    return (
        <form
            ref={formRef}
            noValidate
            aria-labelledby="rescue-title"
            className="flex flex-col gap-4"
            onSubmit={(event) => {
                event.preventDefault();
                form.post('/rescue', {
                    onError: focusError,
                    onFinish: () => form.reset('password', 'password_confirmation'),
                });
            }}
        >
            <div className="mb-1 flex flex-col gap-1.5 text-center">
                <h1 id="rescue-title" className="text-display">
                    Choose a new password
                </h1>
                <p className="text-[12.5px] leading-relaxed [overflow-wrap:anywhere] text-fg-muted">
                    For <span className="text-fg">{rescue.email}</span>
                </p>
            </div>
            {rescue.second_factor && (
                <Banner tone="info">
                    Saving also removes the passkeys and the authenticator app of this account. You can set them up
                    again after you sign in.
                </Banner>
            )}
            {rescue.signs_out && (
                <Banner tone="info">
                    This browser is signed in as{' '}
                    <span className="font-medium [overflow-wrap:anywhere]">{rescue.signs_out}</span>. Saving signs that
                    account out here.
                </Banner>
            )}
            <input type="text" name="username" autoComplete="username" value={rescue.email} readOnly hidden />
            <Field label="New password (at least 12 characters)" error={form.errors.password}>
                {({ id, describedBy, invalid }) => (
                    <PasswordInput
                        id={id}
                        name="password"
                        what="new password"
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
                <Button type="submit" loading={form.processing} loadingText="Saving">
                    Save password
                </Button>
            </ActionBar>
            <p className="text-center text-xs leading-relaxed text-pretty text-fg-muted">
                Every browser that is signed in to this account is signed out. Then you sign in with the new password.
            </p>
        </form>
    );
}
