import { Link, useForm, usePage } from '@inertiajs/react';
import { useRef, useState } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Field, TextInput } from '@/components/Field';
import { PasswordInput } from '@/components/PasswordInput';
import { SettingsLayout } from '@/layouts/SettingsLayout';
import { Time } from '@/components/Time';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { FormLayout, Context } from '@/layouts/FormLayout';

interface ProfileProps {
    two_factor: boolean;
    ssh_key_count: number;
    activity: [string, string | null][];
}

export default function Profile({ two_factor, ssh_key_count, activity }: ProfileProps) {
    const { auth, team } = usePage().props;
    const profile = useForm({ name: auth.user?.name ?? '' });
    // A new form after Cancel, so its passwords are hidden again.
    const [round, setRound] = useState(0);
    const password = useForm({ current_password: '', password: '', password_confirmation: '' });
    const nameRef = useRef<HTMLFormElement>(null);
    const passwordRef = useRef<HTMLFormElement>(null);
    const focusName = useFocusFirstError(nameRef, profile.errors);
    const focusPassword = useFocusFirstError(passwordRef, password.errors);
    const row = 'flex min-h-6 items-center justify-between gap-3 text-fg hover:underline';
    return (
        <SettingsLayout title="Profile">
            <FormLayout
                asideAt="2xl"
                aside={
                    <>
                        <Context icon="firewall" title="Account access">
                            <Link href="/settings/security" className={row}>
                                Two-factor sign-in{' '}
                                <span className={two_factor ? 'text-success-fg' : 'text-attention-fg'}>
                                    {two_factor ? 'On' : 'Turn on'}
                                </span>
                            </Link>
                            <Link href="/settings/ssh-keys" className={row}>
                                SSH keys{' '}
                                <span className={ssh_key_count ? 'nums text-fg-2' : 'text-accent-fg'}>
                                    {ssh_key_count ? `${ssh_key_count} saved` : 'Add a key'}
                                </span>
                            </Link>
                            <p className="border-t border-line pt-3">
                                Changing your password signs you out on other devices.
                            </p>
                        </Context>
                        {activity.length > 0 && (
                            <Context icon="history" title="Recent sessions" fold="Last activity on your account">
                                <p>Last activity for up to five sessions on your account.</p>
                                <ul className="nums divide-y divide-line-muted">
                                    {activity.map(([at, ip], i) => (
                                        <li key={i} className="flex flex-wrap justify-between gap-2 py-1">
                                            <span className="font-mono text-fg">{ip ?? 'Unknown address'}</span>
                                            <Time at={at} mode="date" focusable />
                                        </li>
                                    ))}
                                </ul>
                            </Context>
                        )}
                        <Context icon="team" title="Current workspace">
                            <Link href="/settings/team" className={row}>
                                {team?.name} <span className="text-accent-fg">Members and roles</span>
                            </Link>
                        </Context>
                    </>
                }
            >
                <Card>
                    <CardHeader title="Personal details" icon="user" />
                    <form
                        ref={nameRef}
                        className="grid gap-4 px-4 pb-4"
                        onSubmit={(event) => {
                            event.preventDefault();
                            profile.patch('/settings/profile', {
                                preserveScroll: true,
                                onError: focusName,
                                onSuccess: () => {
                                    const name = profile.data.name.trim();
                                    profile.setData('name', name);
                                    profile.setDefaults({ name });
                                },
                            });
                        }}
                    >
                        <Field label="Name" error={profile.errors.name}>
                            {({ id, describedBy, invalid }) => (
                                <TextInput
                                    id={id}
                                    name="name"
                                    autoComplete="name"
                                    aria-describedby={describedBy}
                                    aria-invalid={invalid}
                                    required
                                    maxLength={255}
                                    value={profile.data.name}
                                    onChange={(e) => profile.setData('name', e.target.value)}
                                />
                            )}
                        </Field>
                        <div>
                            <p className="text-[12.5px] font-medium text-fg">Sign-in email</p>
                            <p className="mt-1.5 font-mono text-ui text-fg-2">{auth.user?.email}</p>
                        </div>
                        {/* The buttons appear once the name changes, settling in (ui-enter). */}
                        {profile.isDirty && (
                            <ActionBar
                                className="ui-enter"
                                busy={profile.processing}
                                cancel={() => {
                                    profile.reset();
                                    profile.clearErrors();
                                }}
                            >
                                <Button type="submit" variant="primary" loading={profile.processing}>
                                    Save name
                                </Button>
                            </ActionBar>
                        )}
                    </form>
                </Card>
                <Card>
                    <CardHeader title="Change password" id="password" className="scroll-mt-20" icon="firewall" />
                    <form
                        key={round}
                        ref={passwordRef}
                        className="grid gap-4 px-4 pb-4"
                        onSubmit={(event) => {
                            event.preventDefault();
                            password.put('/settings/password', {
                                preserveScroll: true,
                                onError: focusPassword,
                                onSuccess: () => password.reset(),
                            });
                        }}
                    >
                        <input type="hidden" autoComplete="username" value={auth.user?.email ?? ''} />
                        {(
                            [
                                ['current_password', 'Current password'],
                                ['password', 'New password'],
                                ['password_confirmation', 'Confirm new password'],
                            ] as const
                        ).map(([name, label]) => (
                            <Field
                                key={name}
                                label={label}
                                error={password.errors[name]}
                                hint={name === 'password' ? 'Use at least 12 characters.' : undefined}
                            >
                                {({ id, describedBy, invalid }) => (
                                    <PasswordInput
                                        id={id}
                                        name={name}
                                        autoComplete={name === 'current_password' ? 'current-password' : 'new-password'}
                                        what={label.toLowerCase()}
                                        aria-describedby={describedBy}
                                        aria-invalid={invalid}
                                        required
                                        value={password.data[name]}
                                        onChange={(e) => password.setData(name, e.target.value)}
                                    />
                                )}
                            </Field>
                        ))}
                        <ActionBar
                            busy={password.processing}
                            cancel={
                                password.isDirty
                                    ? () => {
                                          password.reset();
                                          password.clearErrors();
                                          setRound(round + 1);
                                      }
                                    : undefined
                            }
                        >
                            <Button type="submit" variant="primary" loading={password.processing}>
                                Change password
                            </Button>
                        </ActionBar>
                    </form>
                </Card>
            </FormLayout>
        </SettingsLayout>
    );
}
