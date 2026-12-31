import { router, useForm, usePage } from '@inertiajs/react';
import { useRef } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { AuthFrame } from '@/components/AuthFrame';
import { Button } from '@/components/Button';
import { Field, TextInput } from '@/components/Field';
import { Banner } from '@/components/FormAlert';
import { useFlash } from '@/hooks/useFlash';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';

/** For someone who is in no team, or whose role only a newer version knows: they start one, or sign out. */
export default function NoTeam({ unknown_role = false }: { unknown_role?: boolean }) {
    const { auth } = usePage().props;
    const { success } = useFlash();
    const form = useForm({ name: '' });
    const ref = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(ref, form.errors);
    return (
        <AuthFrame>
            <div className="flex flex-col gap-6">
                <div className="flex flex-col gap-1.5 text-center [overflow-wrap:anywhere]">
                    <h1 className="text-display text-balance">
                        {unknown_role ? 'Your role is unknown' : 'You are not in a team'}
                    </h1>
                    <p className="text-[12.5px] leading-relaxed text-pretty text-fg-muted">
                        You are signed in as {auth.user?.email}.{' '}
                        {unknown_role
                            ? 'This version of Sokmo does not know your role in your team, so it shows nothing of it. Ask the owner of this panel to update Sokmo, or create a team of your own.'
                            : 'Open an invitation link to join a team, or create your own.'}
                    </p>
                </div>
                {success && (
                    <Banner tone="info" role="status">
                        {success}
                    </Banner>
                )}
                <form
                    ref={ref}
                    noValidate
                    className="flex flex-col gap-4"
                    onSubmit={(event) => {
                        event.preventDefault();
                        form.post('/teams', { onError: focusError });
                    }}
                >
                    <Field label="Team name" error={form.errors.name}>
                        {({ id, describedBy, invalid }) => (
                            <TextInput
                                id={id}
                                name="name"
                                aria-describedby={describedBy}
                                aria-invalid={invalid}
                                value={form.data.name}
                                onChange={(event) => form.setData('name', event.target.value)}
                                autoComplete="organization"
                                maxLength={100}
                                required
                            />
                        )}
                    </Field>
                    <ActionBar>
                        <Button type="submit" loading={form.processing} loadingText="Creating">
                            Create team
                        </Button>
                    </ActionBar>
                </form>
                <Button variant="invisible" className="self-center" onClick={() => router.post('/logout')}>
                    Sign out
                </Button>
            </div>
        </AuthFrame>
    );
}
