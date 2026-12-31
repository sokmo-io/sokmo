import { router, useForm, usePage } from '@inertiajs/react';
import { useEffect, useRef, useState, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { ConfirmButton, CopyButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card, CardHeader, CardBody } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput } from '@/components/Field';
import { Banner, FormAlert } from '@/components/FormAlert';
import { Plus } from '@/components/icons';
import { Fact, Facts, FoldedCard, SheetRow } from '@/components/Phone';
import { RolePicker } from '@/components/RolePicker';
import { StatusPill } from '@/components/Badge';
import { Time } from '@/components/Time';
import { notify } from '@/components/Toast';
import { useFlash } from '@/hooks/useFlash';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { useNow } from '@/hooks/useNow';
import { useRoomy } from '@/hooks/useWide';
import { FormLayout, Context } from '@/layouts/FormLayout';
import { SettingsLayout } from '@/layouts/SettingsLayout';
import { formatList, plural } from '@/lib/format';
import { repoDocs } from '@/lib/guides';
import { aRole, isLower, roles } from '@/lib/roles';
import type { TeamInvitation, TeamMember, TeamPageProps } from '@/types/pages';
import type { NewInvitation, SavedRole, TeamRole } from '@/types/shared';

const INVITATIONS = '/settings/team/invitations';

function failed(errors: Record<string, string>) {
    notify('error', Object.values(errors)[0] ?? 'That didn’t work. Please try again.');
}

export default function Team({
    members,
    invitations = [],
    unsynced_sites = [],
    can_invite = false,
    grantable_roles = [],
    is_last_owner = false,
    mail_ready = false,
}: TeamPageProps) {
    const { team, teams } = usePage().props;
    const name = team?.name ?? 'this team';
    const role = teams?.find((item) => item.id === team?.id)?.role;
    const { invitation } = useFlash();
    const [inviting, setInviting] = useState(false);

    return (
        <SettingsLayout title="Team" description="Who is in this workspace, and what each person can change.">
            {/* Before the new link, so that closing it gives focus back first and the link can take it. */}
            {can_invite && (
                <InviteDialog
                    open={inviting}
                    onClose={() => setInviting(false)}
                    team={name}
                    options={grantable_roles}
                    mailReady={mail_ready}
                />
            )}
            <FormLayout
                asideAt="2xl"
                aside={
                    <Context icon="user" title="Roles" fold={`You are ${role ? aRole(role) : 'a member'} of ${name}`}>
                        <p className="text-fg">
                            You are {role ? aRole(role) : 'a member'} of {name}.
                        </p>
                        {(Object.keys(roles) as TeamRole[]).map((item) => (
                            <p key={item}>
                                <strong className="font-medium text-fg capitalize">{item}</strong> · {roles[item]}
                            </p>
                        ))}
                    </Context>
                }
            >
                {invitation && <NewLink invitation={invitation} covered={inviting} />}
                {unsynced_sites.length > 0 && (
                    <Banner folded tone="warning" title="SSH keys are still being updated">
                        The server has not confirmed the latest keys for {formatList(unsynced_sites)} yet. Someone who
                        was removed may still get in there over SSH until it does. Sokmo keeps trying; the site’s SSH
                        access shows why it fails.
                    </Banner>
                )}
                <Card as="section" aria-labelledby="members-title">
                    <CardHeader
                        id="members-title"
                        icon="team"
                        title={name}
                        description={plural(members.length, 'member')}
                        actions={
                            can_invite && (
                                <Button size="sm" icon={Plus} aria-haspopup="dialog" onClick={() => setInviting(true)}>
                                    Invite
                                </Button>
                            )
                        }
                    />
                    <ul className="divide-y divide-line-muted border-t border-line">
                        {members.map((member) => (
                            <MemberRow
                                key={member.id}
                                member={member}
                                team={name}
                                options={grantable_roles}
                                lastOwner={is_last_owner}
                            />
                        ))}
                    </ul>
                </Card>
                {can_invite && (
                    <Card as="section" aria-labelledby="invitations-title">
                        <CardHeader
                            id="invitations-title"
                            icon="clock"
                            title="Pending invitations"
                            description="each link works once, for 7 days"
                        />
                        {invitations.length > 0 ? (
                            <ul className="divide-y divide-line-muted border-t border-line">
                                {invitations.map((item) => (
                                    <InvitationRow key={item.id} invitation={item} />
                                ))}
                            </ul>
                        ) : (
                            <p className="px-4 pb-4 text-[12.5px] text-fg-muted">Nobody is waiting to join.</p>
                        )}
                    </Card>
                )}
                <Leave team={name} lastOwner={is_last_owner} />
            </FormLayout>
        </SettingsLayout>
    );
}

const emailed: Record<NewInvitation['emailed'], (email: string) => string> = {
    sent: (email) => `Sokmo emailed it to ${email}. You can also pass it on yourself.`,
    failed: (email) => `Sokmo could not email it to ${email}. Pass it on yourself.`,
    not_set_up: () => 'No email was sent, because this panel has no mail server. Pass it on yourself.',
};

/** The link of a new invitation. The panel keeps only a hash, so this is the one time it shows. */
function NewLink({ invitation, covered }: { invitation: NewInvitation; covered: boolean }) {
    const title = useRef<HTMLHeadingElement>(null);
    const seen = useRef('');
    // A dialog that is still open keeps focus; go to the link once it has closed.
    useEffect(() => {
        if (!covered && seen.current !== invitation.link) {
            seen.current = invitation.link;
            title.current?.focus();
        }
    }, [covered, invitation.link]);

    return (
        <Card
            as="section"
            tone={invitation.emailed === 'failed' ? 'attention' : 'success'}
            aria-labelledby="new-link-title"
            className="flex flex-col gap-3 px-4 py-3.5"
        >
            <div className="flex min-w-0 flex-col gap-0.5">
                <h2
                    ref={title}
                    tabIndex={-1}
                    id="new-link-title"
                    className="w-fit text-answer outline-offset-4 [overflow-wrap:anywhere]"
                >
                    Invitation link for {invitation.email}
                </h2>
                <p className="text-[12.5px] text-fg-2 [overflow-wrap:anywhere]">
                    {emailed[invitation.emailed](invitation.email)} It is shown only once.
                </p>
            </div>
            <div className="flex flex-wrap items-center gap-2">
                <code className="min-w-0 flex-[1_1_280px] rounded-md border border-line bg-panel px-3 py-[7px] font-mono text-[12px] leading-[18px] break-all text-fg select-all">
                    {invitation.link}
                </code>
                <CopyButton value={invitation.link} label="Copy link" />
            </div>
        </Card>
    );
}

function InviteDialog({
    open,
    onClose,
    team,
    options,
    mailReady,
}: {
    open: boolean;
    onClose: () => void;
    team: string;
    options: TeamRole[];
    mailReady: boolean;
}) {
    const form = useForm<{ email: string; role: TeamRole }>({ email: '', role: 'viewer' });
    const ref = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(ref, form.errors);

    function close() {
        form.reset();
        form.clearErrors();
        onClose();
    }

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        const input = event.currentTarget.querySelector<HTMLInputElement>('[name=email]');
        if (!form.data.email.trim() || input?.validity.typeMismatch) {
            form.setError('email', 'Enter a valid email address.');
            focusError();
            return;
        }
        form.post(INVITATIONS, { preserveScroll: true, onSuccess: close, onError: focusError });
    }

    return (
        <Dialog
            open={open}
            onClose={close}
            locked={form.processing}
            title={`Invite someone to ${team}`}
            description={
                mailReady ? (
                    'Sokmo emails them a link, and shows it to you once.'
                ) : (
                    <>
                        You get a link to pass on. This panel has no mail server, so Sokmo does not email it.{' '}
                        <a
                            href={repoDocs.mail}
                            target="_blank"
                            rel="noopener noreferrer"
                            className="text-accent-fg hover:underline"
                        >
                            How to set it up<span className="sr-only"> (opens in a new tab)</span>
                        </a>
                    </>
                )
            }
        >
            <form ref={ref} onSubmit={submit} className="flex flex-col gap-4" noValidate>
                <Field
                    label="Email"
                    hint="Only an account with this address can use the link."
                    error={form.errors.email}
                >
                    {({ id, describedBy, invalid }) => (
                        <TextInput
                            id={id}
                            type="email"
                            name="email"
                            data-autofocus
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            value={form.data.email}
                            onChange={(event) => {
                                form.setData('email', event.target.value);
                                form.clearErrors('email');
                            }}
                            autoComplete="off"
                            autoCapitalize="none"
                            spellCheck={false}
                            required
                        />
                    )}
                </Field>
                <RolePicker
                    value={form.data.role}
                    options={options}
                    onChange={(role) => form.setData('role', role)}
                    error={form.errors.role}
                />
                <ActionBar cancel={close} busy={form.processing}>
                    <Button type="submit" loading={form.processing} loadingText="Inviting">
                        Invite
                    </Button>
                </ActionBar>
            </form>
        </Dialog>
    );
}

function MemberRow({
    member,
    team,
    options,
    lastOwner,
}: {
    member: TeamMember;
    team: string;
    options: TeamRole[];
    lastOwner: boolean;
}) {
    const [changing, setChanging] = useState(false);
    const [removing, setRemoving] = useState(false);
    const canChange = member.can_manage && !(member.is_you && lastOwner);
    const canRemove = member.can_manage && !member.is_you;
    const roomy = useRoomy();
    const active = <Time prefix="Active " at={member.last_active_at} fallback="Not active yet" />;
    const remove = canRemove && (
        <ConfirmButton
            variant="danger"
            srLabel={member.name}
            question={`Remove ${member.name} from ${team}?`}
            description={<Removal member={member} />}
            confirmLabel="Remove"
            busyLabel="Removing"
            busy={removing}
            onConfirm={() =>
                router.delete(`/settings/team/members/${member.id}`, {
                    preserveScroll: true,
                    onStart: () => setRemoving(true),
                    onError: failed,
                    onFinish: () => setRemoving(false),
                })
            }
        >
            Remove
        </ConfirmButton>
    );
    const roleDialog = canChange && (
        <RoleDialog member={member} options={options} open={changing} onClose={() => setChanging(false)} />
    );

    if (!roomy) {
        return (
            <li>
                <SheetRow
                    title={member.name}
                    end={
                        <span className="flex items-center gap-2">
                            {member.is_you && <StatusPill tone="ok">You</StatusPill>}
                            <span className="capitalize">{member.role}</span>
                        </span>
                    }
                    line={active}
                    about={member.email}
                >
                    {(close) => (
                        <>
                            <Facts>
                                <Fact name="Role">
                                    <span className="capitalize">{member.role}</span>
                                </Fact>
                                <Fact name="Last active">
                                    <Time at={member.last_active_at} fallback="Not active yet" />
                                </Fact>
                            </Facts>
                            {(canChange || canRemove) && (
                                <div className="flex justify-end gap-2">
                                    {remove}
                                    {canChange && (
                                        <Button
                                            aria-haspopup="dialog"
                                            onClick={() => {
                                                close();
                                                setChanging(true);
                                            }}
                                        >
                                            Change role<span className="sr-only"> of {member.name}</span>
                                        </Button>
                                    )}
                                </div>
                            )}
                        </>
                    )}
                </SheetRow>
                {roleDialog}
            </li>
        );
    }

    return (
        <li className="flex flex-wrap items-center gap-x-4 gap-y-2.5 px-4 py-3 text-ui">
            <div className="min-w-0 flex-[1_1_14rem]">
                <p className="flex flex-wrap items-center gap-x-2 gap-y-1 font-medium">
                    <span className="[overflow-wrap:anywhere]">{member.name}</span>
                    {member.is_you && <StatusPill tone="ok">You</StatusPill>}
                </p>
                <p className="mt-0.5 text-xs text-fg-muted [overflow-wrap:anywhere]">
                    {member.email && <>{member.email} · </>}
                    {active}
                </p>
            </div>
            <span className="text-xs text-fg-muted capitalize">{member.role}</span>
            {(canChange || canRemove) && (
                <div className="flex gap-2 max-sm:basis-full">
                    {canChange && (
                        <Button variant="default" aria-haspopup="dialog" onClick={() => setChanging(true)}>
                            Change role<span className="sr-only"> of {member.name}</span>
                        </Button>
                    )}
                    {remove}
                </div>
            )}
            {roleDialog}
        </li>
    );
}

function Removal({ member }: { member: TeamMember }) {
    const servers = member.root_servers ?? [];
    return (
        <div className="flex flex-col gap-2">
            <p>
                They lose access to the panel at once, with their access tokens, connected apps and the invitations they
                sent. Their SSH keys on this team’s sites go as soon as each server answers.
            </p>
            <p>
                {servers.length > 0
                    ? `Their SSH key on root stays on ${formatList(servers)}: remove it on the server yourself.`
                    : 'SSH keys on the root account of a server are not changed.'}
            </p>
        </div>
    );
}

function RoleDialog({
    member,
    options,
    open,
    onClose,
}: {
    member: TeamMember;
    options: TeamRole[];
    open: boolean;
    onClose: () => void;
}) {
    const form = useForm<{ role: SavedRole; member?: string }>({ role: member.role });
    const { role } = form.data;

    // The role may have changed since this row was drawn.
    useEffect(() => {
        if (open) form.setData('role', member.role);
    }, [open, member.role]);

    function close() {
        form.clearErrors();
        onClose();
    }

    function submit(event: FormEvent) {
        event.preventDefault();
        if (role === member.role) {
            close();
            return;
        }
        form.put(`/settings/team/members/${member.id}`, { preserveScroll: true, onSuccess: close });
    }

    return (
        <Dialog
            open={open}
            onClose={close}
            locked={form.processing}
            title={member.is_you ? 'Change your own role?' : `Change the role of ${member.name}?`}
            description={`${member.is_you ? 'You are' : `${member.name} is`} ${aRole(member.role)} now. The new role counts at once.`}
        >
            <form onSubmit={submit} className="flex flex-col gap-4">
                <RolePicker
                    value={role}
                    options={options}
                    onChange={(next) => form.setData('role', next)}
                    error={form.errors.role}
                />
                {isLower(role, member.role) && (
                    <p className="text-[12.5px] leading-relaxed text-fg-muted">
                        Access tokens and connected apps that need more than {aRole(role)} may do stop working. SSH
                        access to sites stays until someone revokes it.
                        {member.is_you && ' You cannot undo this yourself.'}
                    </p>
                )}
                <FormAlert messages={[form.errors.member]} />
                <ActionBar cancel={close} busy={form.processing}>
                    <Button type="submit" loading={form.processing} loadingText="Changing">
                        Change role
                    </Button>
                </ActionBar>
            </form>
        </Dialog>
    );
}

function InvitationRow({ invitation }: { invitation: TeamInvitation }) {
    const [busy, setBusy] = useState<'link' | 'cancel'>();
    const expired = Date.parse(invitation.expires_at) <= useNow(30000);
    const url = `${INVITATIONS}/${invitation.id}`;
    const roomy = useRoomy();
    const visit = (what: 'link' | 'cancel') => ({
        preserveScroll: true,
        onStart: () => setBusy(what),
        onError: failed,
        onFinish: () => setBusy(undefined),
    });
    const ends = <Time prefix={expired ? 'Ended ' : 'Ends '} at={invitation.expires_at} mode="datetime" />;
    const broken = !expired && !invitation.backed && (
        <>
            This link does not work:{' '}
            {invitation.role === 'unknown'
                ? 'this version of Sokmo does not know its role. Update Sokmo.'
                : `${invitation.invited_by} may no longer give this role.`}
            {invitation.can_manage && ' Make a new link.'}
        </>
    );

    if (!roomy) {
        return (
            <li>
                <SheetRow
                    title={invitation.email}
                    end={<span className="capitalize">{invitation.role}</span>}
                    line={broken ? <span className="text-attention-fg">This link does not work</span> : ends}
                    about={
                        <>
                            Invited by {invitation.invited_by} · {ends}
                        </>
                    }
                >
                    {(close) => (
                        <>
                            {broken && <p className="text-[13px] text-attention-fg">{broken}</p>}
                            {invitation.can_manage && (
                                <div className="flex flex-wrap justify-end gap-2">
                                    <Button
                                        variant="danger"
                                        aria-label={`Cancel the invitation for ${invitation.email}`}
                                        loading={busy === 'cancel'}
                                        disabled={busy === 'link'}
                                        onClick={() => router.delete(url, visit('cancel'))}
                                    >
                                        Cancel the invitation
                                    </Button>
                                    <Button
                                        aria-label={`New link for ${invitation.email}`}
                                        loading={busy === 'link'}
                                        disabled={busy === 'cancel'}
                                        onClick={() =>
                                            // The new link shows at the top of the page.
                                            router.post(`${url}/link`, {}, { ...visit('link'), onSuccess: close })
                                        }
                                    >
                                        New link
                                    </Button>
                                </div>
                            )}
                            {invitation.can_manage && (
                                <p className="text-[12px] text-fg-muted">A new link ends the old link.</p>
                            )}
                        </>
                    )}
                </SheetRow>
            </li>
        );
    }

    return (
        <li className="flex flex-wrap items-center gap-x-4 gap-y-2.5 px-4 py-3 text-ui">
            <div className="min-w-0 flex-[1_1_14rem]">
                <p className="font-medium [overflow-wrap:anywhere]">{invitation.email}</p>
                <p className="mt-0.5 text-xs text-fg-muted [overflow-wrap:anywhere]">
                    Invited by {invitation.invited_by} · {ends}
                </p>
                {broken && <p className="mt-0.5 text-xs text-attention-fg [overflow-wrap:anywhere]">{broken}</p>}
            </div>
            <span className="text-xs text-fg-muted capitalize">{invitation.role}</span>
            {invitation.can_manage && (
                <div className="flex gap-2 max-sm:basis-full">
                    <Button
                        variant="default"
                        aria-label={`New link for ${invitation.email}`}
                        title="Ends the old link"
                        loading={busy === 'link'}
                        disabled={busy === 'cancel'}
                        onClick={() => router.post(`${url}/link`, {}, visit('link'))}
                    >
                        New link
                    </Button>
                    <Button
                        variant="danger"
                        aria-label={`Cancel the invitation for ${invitation.email}`}
                        loading={busy === 'cancel'}
                        disabled={busy === 'link'}
                        onClick={() => router.delete(url, visit('cancel'))}
                    >
                        Cancel
                    </Button>
                </div>
            )}
        </li>
    );
}

function Leave({ team, lastOwner }: { team: string; lastOwner: boolean }) {
    const [busy, setBusy] = useState(false);
    const roomy = useRoomy();
    const what = lastOwner
        ? 'You are the only owner, and a team needs one. Make someone else an owner first, then you can leave.'
        : 'You lose access at once. Someone has to invite you again to come back.';
    const button = !lastOwner && (
        <ConfirmButton
            variant="danger"
            question={`Leave ${team}?`}
            description="Your access tokens, connected apps, SSH keys on this team’s sites and the invitations you sent go too."
            confirmLabel="Leave team"
            busyLabel="Leaving"
            busy={busy}
            onConfirm={() =>
                router.delete('/settings/team/membership', {
                    onStart: () => setBusy(true),
                    onError: failed,
                    onFinish: () => setBusy(false),
                })
            }
        >
            Leave team
        </ConfirmButton>
    );
    if (!roomy) {
        return (
            <FoldedCard
                icon="arrow-left"
                title="Leave team"
                line={lastOwner ? 'You are the only owner' : 'You lose access at once'}
                about={what}
            >
                {button && <div className="flex justify-end">{button}</div>}
            </FoldedCard>
        );
    }
    return (
        <Card as="section" aria-labelledby="leave-title">
            <CardHeader id="leave-title" icon="team" title="Leave team" />
            <CardBody className="flex flex-wrap items-center justify-between gap-3 text-[12.5px] text-fg-muted">
                <p className="min-w-0 flex-[1_1_16rem] leading-relaxed">{what}</p>
                {button}
            </CardBody>
        </Card>
    );
}
