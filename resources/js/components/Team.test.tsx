// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import Invitation from '@/pages/Auth/Invitation';
import NoTeam from '@/pages/Auth/NoTeam';
import ErrorPage from '@/pages/Error';
import Team from '@/pages/Settings/Team';
import type { OpenInvitation, TeamMember, TeamPageProps } from '@/types/pages';
import type { TeamRole } from '@/types/shared';

const page = vi.hoisted(() => ({ url: '/settings/team', props: {}, flash: {} }) as Record<string, unknown>);
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => page,
}));

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
    page.flash = {};
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    history.replaceState(null, '', '/');
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
});

const text = () => document.body.textContent ?? '';
const show = (node: ReactNode) => act(() => root.render(node));
const buttons = () => [...document.querySelectorAll('button')];

/** What a screen reader calls it, without the hidden "busy" text. */
function nameOf(item: Element) {
    const copy = item.cloneNode(true) as Element;
    for (const hidden of copy.querySelectorAll('[aria-hidden=true]')) hidden.remove();
    return item.getAttribute('aria-label') ?? copy.textContent?.trim();
}

function button(name: string, within: ParentNode = document) {
    const found = [...within.querySelectorAll('button')].find((item) => nameOf(item) === name);
    if (!found) throw new Error(`no button "${name}"`);
    return found;
}

function dialog() {
    return document.querySelector<HTMLDialogElement>('dialog[open]')!;
}

function fill(name: string, value: string) {
    const input = document.querySelector<HTMLInputElement>(`[name=${name}]`)!;
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, value);
        input.dispatchEvent(new Event('input', { bubbles: true }));
    });
}

const allowed: Record<TeamRole, TeamRole[]> = {
    owner: ['owner', 'admin', 'deployer', 'viewer'],
    admin: ['deployer', 'viewer'],
    deployer: [],
    viewer: [],
};

/** The Team page as the backend sends it to someone with this role. */
function teamAs(role: TeamRole, more: Partial<TeamPageProps> = {}) {
    page.props = {
        auth: { user: { name: 'Alex', email: 'alex@example.com' } },
        team: { id: 'acme', name: 'Acme' },
        teams: [{ id: 'acme', name: 'Acme', role }],
    };
    const manages = allowed[role].length > 0;
    const people: [string, TeamRole][] = [
        ['Alex', role],
        ['Olive', 'owner'],
        ['Anna', 'deployer'],
    ];
    const members: TeamMember[] = people.map(([name, its], index) => ({
        id: name.toLowerCase(),
        name,
        ...(manages && { email: `${name.toLowerCase()}@example.com` }),
        role: its,
        last_active_at: null,
        is_you: index === 0,
        can_manage: allowed[role].includes(its),
        root_servers: name === 'Anna' ? ['web-1'] : [],
    }));
    show(
        <Team
            members={members}
            invitations={
                manages
                    ? [
                          {
                              id: 'one',
                              email: 'ben@example.com',
                              role: 'viewer',
                              invited_by: 'Olive',
                              expires_at: '2099-01-01T00:00:00Z',
                              backed: true,
                              can_manage: true,
                          },
                      ]
                    : []
            }
            can_invite={manages}
            grantable_roles={allowed[role]}
            {...more}
        />,
    );
}

it.each(['deployer', 'viewer'] as const)('shows a %s the list and only their own way out', (role) => {
    teamAs(role);
    expect(text()).toContain('Anna');
    expect(text()).not.toContain('@example.com');
    expect(text()).not.toContain('Pending invitations');
    const names = buttons().map(nameOf);
    expect(names).toContain('Leave team');
    for (const name of names) expect(name).not.toMatch(/Invite|Remove|Change role|New link/);
});

it('gives an admin controls for deployers and viewers only', () => {
    teamAs('admin');
    expect(text()).toContain('anna@example.com');
    expect(buttons().filter((item) => /^(Change role|Remove)/.test(nameOf(item) ?? ''))).toHaveLength(2);
    act(() => button('Invite').click());
    const roles = [...dialog().querySelectorAll<HTMLInputElement>('[name=role]')].map((item) => item.value);
    expect(roles).toEqual(['deployer', 'viewer']);
});

it('tells the last owner why they cannot leave or step down', () => {
    teamAs('owner', { is_last_owner: true });
    expect(text()).toContain('You are the only owner');
    expect(buttons().some((item) => nameOf(item) === 'Leave team')).toBe(false);
    expect(buttons().some((item) => nameOf(item) === 'Change role of Alex')).toBe(false);
});

it('says what removing someone does, then asks the server', () => {
    const remove = vi.spyOn(router, 'delete').mockImplementation(() => {});
    teamAs('owner');
    act(() => button('Remove Anna').click());
    expect(dialog().textContent).toContain('Remove Anna from Acme?');
    expect(dialog().textContent).toContain('They lose access to the panel at once');
    expect(dialog().textContent).toContain('SSH keys on this team’s sites go as soon as each server answers');
    expect(dialog().textContent).toContain('stays on web-1');
    expect(remove).not.toHaveBeenCalled();
    act(() => button('Remove', dialog()).click());
    expect(remove).toHaveBeenCalledExactlyOnceWith('/settings/team/members/anna', expect.anything());
});

it('changes a role, and warns only when the new one is lower', () => {
    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    teamAs('owner');
    act(() => button('Change role of Anna').click());
    const pick = (role: string) => act(() => dialog().querySelector<HTMLInputElement>(`[value=${role}]`)!.click());
    pick('admin');
    expect(dialog().textContent).not.toContain('stop working');
    pick('viewer');
    expect(dialog().textContent).toContain('stop working');
    act(() => button('Change role', dialog()).click());
    expect(put.mock.lastCall?.[0]).toBe('/settings/team/members/anna');
    expect(put.mock.lastCall?.[1]).toMatchObject({ role: 'viewer' });
});

it('invites with an email and a role', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    teamAs('owner');
    act(() => button('Invite').click());
    expect(dialog().textContent).toContain('no mail server');
    act(() => button('Invite', dialog()).click());
    expect(post).not.toHaveBeenCalled();
    expect(dialog().textContent).toContain('Enter a valid email address.');
    fill('email', 'cara@example.com');
    act(() => dialog().querySelector<HTMLInputElement>('[value=admin]')!.click());
    act(() => button('Invite', dialog()).click());
    expect(post.mock.lastCall?.slice(0, 2)).toEqual([
        '/settings/team/invitations',
        { email: 'cara@example.com', role: 'admin' },
    ]);
});

it.each([
    ['sent', 'Sokmo emailed it to ben@example.com'],
    ['failed', 'could not email it'],
    ['not_set_up', 'No email was sent'],
])('shows a new link once and says when the email was %s', (emailed, words) => {
    page.flash = {
        invitation: { email: 'ben@example.com', link: 'https://panel.example.com/invitation#abc', emailed },
    };
    teamAs('owner');
    expect(text()).toContain(words);
    expect(text()).toContain('https://panel.example.com/invitation#abc');
    expect(document.activeElement?.id).toBe('new-link-title');
    expect(button('Copy link')).toBeTruthy();
});

it('says which links are dead, and offers a new one', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    const invitation = {
        id: 'one',
        email: 'ben@example.com',
        role: 'viewer' as const,
        invited_by: 'Olive',
        can_manage: true,
        backed: true,
    };
    teamAs('owner', {
        invitations: [
            { ...invitation, expires_at: '2020-01-01T00:00:00Z' },
            { ...invitation, id: 'two', email: 'cara@example.com', expires_at: '2099-01-01T00:00:00Z', backed: false },
        ],
        unsynced_sites: ['shop.example.com'],
    });
    expect(text()).toContain('Ended');
    expect(text()).toContain('Olive may no longer give this role');
    expect(text()).toContain('has not confirmed the latest keys for shop.example.com');
    act(() => button('New link for cara@example.com').click());
    expect(post).toHaveBeenCalledExactlyOnceWith('/settings/team/invitations/two/link', {}, expect.anything());
});

const invitation: OpenInvitation = {
    team: 'Acme',
    role: 'deployer',
    invited_by: 'Olive',
    email: 'ben@example.com',
    expires_at: '2099-01-01T00:00:00Z',
    can: ['See sites, servers and logs', 'Deploy and roll back'],
    sends_code: true,
    id: 'invited',
    next: 'join',
    waiting: null,
};

it('takes the token out of the address before it opens the invitation', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    history.replaceState(null, '', '/invitation#secret');
    show(<Invitation invitation={null} />);
    expect(location.hash).toBe('');
    expect(post).toHaveBeenCalledExactlyOnceWith('/invitation/link', { token: 'secret' }, expect.anything());
    expect(text()).toContain('Opening your invitation');
    expect(text()).not.toContain('does not work');
});

it('offers the one step that fits the person', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    const remove = vi.spyOn(router, 'delete').mockImplementation(() => {});
    page.props = { auth: { user: { name: 'Mel', email: 'mel@example.com' } } };

    show(<Invitation invitation={invitation} />);
    expect(text()).toContain('Olive invited you to Acme');
    expect(text()).toContain('You join as a deployer.');
    act(() => button('Join team').click());
    expect(post).toHaveBeenCalledExactlyOnceWith('/invitation', {}, expect.anything());

    show(<Invitation invitation={{ ...invitation, next: 'switch_account' }} />);
    expect(text()).toContain('ben@example.com');
    expect(text()).toContain('You are signed in as mel@example.com');
    expect(buttons().some((item) => item.textContent?.includes('Join'))).toBe(false);
    act(() => button('Sign out and continue').click());
    expect(remove).toHaveBeenCalledExactlyOnceWith('/invitation/session', expect.anything());

    show(<Invitation invitation={{ ...invitation, next: 'account' }} />);
    expect(text()).toContain('Deploy and roll back');
    expect(text()).toContain('Your email');
    // Also somebody with an account finds the way on.
    expect(document.querySelector('a[href="/login"]')?.textContent).toBe('Sign in');
    expect(document.querySelector<HTMLInputElement>('[type=email]')!.readOnly).toBe(true);
    fill('name', 'Ben');
    fill('password', 'a-long-password');
    fill('password_confirmation', 'a-long-password');
    act(() => button('Continue').click());
    expect(post.mock.lastCall?.slice(0, 2)).toEqual([
        '/invitation/account',
        { invitation: 'invited', name: 'Ben', password: 'a-long-password', password_confirmation: 'a-long-password' },
    ]);

    // Without a mail server there is no code, so no second step.
    show(<Invitation invitation={{ ...invitation, next: 'account', sends_code: false }} />);
    expect(text()).not.toContain('Your email');
    expect(button('Create account and join')).toBeTruthy();

    show(<Invitation invitation={null} />);
    expect(text()).toContain('This invitation link does not work');
});

it('takes the code from the email and can send another one', () => {
    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    const remove = vi.spyOn(router, 'delete').mockImplementation(() => {});
    page.props = { auth: { user: null } };
    show(<Invitation invitation={{ ...invitation, next: 'code', waiting: 'one' }} />);
    expect(text()).toContain('ben@example.com');
    act(() => button('Join team').click());
    expect(put).not.toHaveBeenCalled();
    expect(text()).toContain('Enter all six digits.');

    act(() => button('send a new code').click());
    expect(post).toHaveBeenCalledExactlyOnceWith('/invitation/code', { waiting: 'one' }, expect.anything());
    act(() => post.mock.lastCall![2]!.onError?.({ email: 'Too many codes went to this address today.' }));
    expect(text()).toContain('Too many codes went to this address today.');

    act(() => document.querySelector<HTMLButtonElement>('[aria-label="Back to your account"]')!.click());
    expect(remove).toHaveBeenCalledExactlyOnceWith(
        '/invitation/account',
        expect.objectContaining({ data: { waiting: 'one' } }),
    );

    // The last digit sends it.
    const boxes = [...document.querySelectorAll<HTMLInputElement>('form input')];
    const typed = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!;
    act(() => {
        typed.set!.call(boxes[0], '012345');
        boxes[0].dispatchEvent(new Event('input', { bubbles: true }));
    });
    expect(put).toHaveBeenCalledOnce();
    expect(put.mock.lastCall?.slice(0, 2)).toEqual(['/invitation/account', { code: '012345', waiting: 'one' }]);
});

it('says what starting over takes away, and offers to sign in first', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    page.props = { auth: { user: null } };
    show(<Invitation invitation={{ ...invitation, next: 'has_account', waiting: 'two' }} />);
    expect(document.querySelector('a[href="/login"]')?.textContent).toBe('Sign in');
    for (const lost of ['SSH keys and passkeys', 'Access tokens and connected apps', 'Two-factor sign-in']) {
        expect(text()).toContain(lost);
    }
    act(() => button('Start over').click());
    expect(post).toHaveBeenCalledExactlyOnceWith('/invitation/replacement', { waiting: 'two' }, expect.anything());
});

it('lets someone without a team start one or sign out', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    page.props = { auth: { user: { name: 'Mel', email: 'mel@example.com' } }, team: null, teams: [] };
    page.flash = { success: 'You left Acme.' };
    show(<NoTeam />);
    expect(text()).toContain('You left Acme.');
    fill('name', 'Mel & Co');
    act(() => button('Create team').click());
    expect(post.mock.lastCall?.slice(0, 2)).toEqual(['/teams', { name: 'Mel & Co' }]);
    act(() => button('Sign out').click());
    expect(post).toHaveBeenLastCalledWith('/logout');
});

it('opens the original link only after the person switches teams', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    const visit = vi.spyOn(router, 'visit').mockImplementation(() => {});
    const path = '/sites/shop/logs?source=scheduler#last';
    history.replaceState(null, '', path);
    const other_team = { id: 'studio', name: 'Studio' };
    show(<ErrorPage other_team={other_team} />);
    expect(post).not.toHaveBeenCalled();
    expect(text()).not.toContain('Page not found');
    act(() => button('Switch to Studio').click());
    expect(post).toHaveBeenCalledExactlyOnceWith('/teams/studio/switch', {}, expect.anything());
    expect(visit).not.toHaveBeenCalled();
    const { onSuccess, onFinish } = post.mock.calls[0][2]!;
    onSuccess?.({ props: { team: other_team } } as never);
    expect(visit).not.toHaveBeenCalled();
    act(() => onFinish?.({} as never));
    expect(visit).toHaveBeenCalledExactlyOnceWith(path);
});

it('offers no team for a missing page', () => {
    show(<ErrorPage error={{ status: 404, message: 'Not found' }} />);
    expect(text()).toContain('Page not found');
    expect(text()).not.toContain('Switch to');
});
