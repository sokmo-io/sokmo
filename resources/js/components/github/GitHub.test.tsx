// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { accountName, accountProblem, registerAddress } from '@/lib/githubAccount';
import GitHub from '@/pages/GitHub/Show';
import type { GitHubConnection, GitHubShowPageProps } from '@/types/pages';

const panel = vi.hoisted(() => ({ demo: false }));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => ({
        url: '/github',
        flash: {},
        props: {
            demo: panel.demo,
            auth: { user: { name: 'Ada' } },
            team: { id: 'active' },
            teams: [{ id: 'active', name: 'Team', role: 'owner' }],
        },
    }),
}));

const app = {
    name: 'Sokmo panel.acme.com',
    html_url: 'https://github.com/apps/sokmo-panel',
    install_url: 'https://github.com/apps/sokmo-panel/installations/new?state=abc',
    installed: true,
};

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

function show(
    shown: (Omit<typeof app, 'install_url'> & { install_url?: string }) | null,
    github?: GitHubConnection,
    pushes?: GitHubShowPageProps['pushes'],
    manage = true,
) {
    act(() =>
        root.render(
            <GitHub
                app={shown}
                github={github}
                manifest="{}"
                register_url="https://github.com/settings/apps/new?state=xyz"
                webhook_url="https://panel.acme.com/webhooks/github"
                pushes={pushes}
                can_manage={manage}
            />,
        ),
    );
}

const text = () => document.body.textContent ?? '';
const link = (label: string) =>
    Array.from(document.querySelectorAll('a')).find((item) => item.textContent?.includes(label));
const button = (label: string) =>
    Array.from(document.querySelectorAll('button')).find((item) => item.textContent?.includes(label));

/** Submits the form, and says whether the browser would have left for GitHub. */
function submit() {
    const form = document.querySelector('form')!;
    const event = new Event('submit', { bubbles: true, cancelable: true });
    act(() => {
        form.dispatchEvent(event);
    });
    return { leaves: !event.defaultPrevented, address: form.action };
}

function type(value: string) {
    const input = document.querySelector<HTMLInputElement>('input:not([type])')!;
    const own = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!;
    act(() => {
        own.set!.call(input, value);
        input.dispatchEvent(new Event('input', { bubbles: true }));
    });
}

it('registers the app for the organization that was typed, and refuses an empty name', () => {
    show(null);
    expect(submit().leaves).toBe(false);
    expect(text()).toContain('Enter the name of the organization.');
    type('acme-labs');
    expect(text()).not.toContain('Enter the name');
    expect(submit()).toEqual({
        leaves: true,
        address: 'https://github.com/organizations/acme-labs/settings/apps/new?state=xyz',
    });
});

it('registers the app under the own account without a name', () => {
    show(null);
    act(() => document.querySelector<HTMLInputElement>('input[value="own"]')!.click());
    expect(submit()).toEqual({ leaves: true, address: 'https://github.com/settings/apps/new?state=xyz' });
});

it('sends nobody to GitHub from a demo', () => {
    panel.demo = true;
    show(null);
    act(() => document.querySelector<HTMLInputElement>('input[value="own"]')!.click());
    expect(submit().leaves).toBe(false);
    panel.demo = false;
});

it('shows one main button for each state', () => {
    show({ ...app, installed: false });
    expect(link('Choose repositories')?.href).toBe(app.install_url);

    show(app, { state: 'not_installed' });
    expect(text()).toContain('Choose the repositories');
    expect(link('Create a site')).toBeUndefined();

    show(app, {
        state: 'installed',
        account: 'acme-labs',
        repositories: [
            { full_name: 'acme-labs/shop', sites: 1 },
            { full_name: 'acme-labs/docs', sites: 0 },
        ],
        settings_url: 'https://github.com',
        permissions: { contents: 'read' },
    });
    expect(text()).toContain('Sokmo reads 2 repositories of acme-labs.');
    expect(Array.from(document.querySelectorAll('ul[aria-label="Repositories"] li'), (row) => row.textContent)).toEqual(
        ['acme-labs/shop1 site', 'acme-labs/docsNo site yet'],
    );
    expect(link('Create a site')).toBeDefined();
});

it('offers no repositories of an app that was deleted on GitHub, only a new one', () => {
    show(app, { state: 'deleted' });
    expect(text()).toContain('The app was deleted on GitHub');
    expect(document.querySelector('a[href*="installations/new"]')).toBeNull();
    expect(link('App settings on GitHub')).toBeUndefined();
    expect(button('Connect again')).toBeDefined();
});

it('changes nothing while GitHub gives no answer', () => {
    show(app);
    expect(text()).toContain('GitHub is connected');
    expect(link('Change repositories')).toBeDefined();

    show(app, { state: 'unknown' });
    expect(text()).toContain('GitHub gave no answer');
    expect(text()).not.toMatch(/is connected|deleted/);
    expect(link('Change repositories')).toBeDefined();
    expect(button('Try again')).toBeDefined();

    show({ ...app, installed: false }, { state: 'unknown' });
    expect(text()).not.toContain('is ready');
    expect(button('Try again')).toBeDefined();
});

it('asks before it replaces a working app, however the form is sent', () => {
    show(app);
    act(() => button('Use another account')!.click());
    expect(submit().leaves).toBe(false);
    expect(text()).toContain('Enter the name of the organization.');
    expect(text()).not.toContain('Replace Sokmo');

    type('acme-labs');
    expect(submit().leaves).toBe(false);
    expect(text()).toContain('Replace Sokmo panel.acme.com?');

    let left = false;
    const form = document.querySelector('form')!;
    form.requestSubmit = () => {
        left = form.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
    };
    const buttons = Array.from(document.querySelectorAll('button')).filter((item) =>
        item.textContent?.includes('Register a new app'),
    );
    act(() => buttons.find((item) => item.type === 'button')!.click());
    expect(left).toBe(true);
});

it('promises that the app cannot change code only when GitHub says so', () => {
    const promise = 'It cannot change your code.';
    show(null);
    expect(text()).not.toContain(promise);
    const installed = {
        state: 'installed' as const,
        account: 'acme-labs',
        repositories: [],
        settings_url: 'https://github.com/x',
    };
    show(app, { ...installed, permissions: { contents: 'read', actions: 'read' } });
    expect(text()).toContain(promise);
    show(app, { ...installed, permissions: { metadata: 'read' } });
    expect(text()).not.toContain(promise);
    show({ ...app, install_url: undefined }, { ...installed, permissions: {} });
    expect(link('Choose repositories')?.href).toBe('https://github.com/x');
    show(app, { ...installed, permissions: { contents: 'write', metadata: 'read' } });
    expect(text()).not.toContain(promise);
    show(app);
    expect(text()).not.toContain(promise);
});

it('reads the name out of what people paste', () => {
    for (const typed of [
        ' acme-labs ',
        '@acme-labs',
        'github.com/acme-labs',
        'https://github.com/acme-labs/shop',
        'https://github.com/orgs/acme-labs/repositories?q=a',
        'https://www.github.com/organizations/acme-labs/settings',
    ]) {
        expect(accountName(typed)).toBe('acme-labs');
    }
    expect(accountProblem('')).toContain('Enter');
    for (const wrong of ['-acme', 'acme-', 'ac--me', 'ac me', 'a'.repeat(40)]) {
        expect(accountProblem(wrong)).toContain('isn’t');
    }
    expect(accountProblem('Acme-1')).toBeNull();
    expect(registerAddress('https://github.com/organizations/old/settings/apps/new?state=a%2Bb', null)).toBe(
        'https://github.com/settings/apps/new?state=a%2Bb',
    );
});

it('says nothing about another address when pushes come here or GitHub does not answer', () => {
    for (const state of ['here', 'unknown'] as const) {
        show(app, undefined, { state });
        expect(text()).not.toContain('another address');
        expect(button('Send pushes here')).toBeUndefined();
    }
});

it('names both addresses and asks before moving pushes away from another panel', () => {
    const patch = vi.spyOn(router, 'patch').mockImplementation(() => {});
    const address = 'https://old.example.com/webhooks/github';
    const away = { state: 'elsewhere' as const, address, app_id: 4242 };
    show(app, undefined, away, false);
    expect(button('Send pushes here')).toBeUndefined();
    show(app, undefined, away);
    expect(text()).toContain('GitHub sends pushes to another address');
    expect(text()).not.toContain('GitHub is connected');
    expect(text()).toContain('They go to old.example.com. This panel, panel.acme.com, does not hear about them');
    act(() => button('Send pushes here')!.click());
    const dialog = document.querySelector('dialog[open]')!;
    expect(dialog.textContent).toContain('stop sending pushes to old.example.com and send them to panel.acme.com');
    expect(patch).not.toHaveBeenCalled();
    act(() => button('Move pushes')!.click());
    expect(patch).toHaveBeenCalledWith('/github/webhook', { app_id: 4242, from: address }, expect.anything());
    patch.mockRestore();
});
