// @vitest-environment happy-dom
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';
import Authorize from '@/pages/OAuth/Authorize';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'button',
    usePage: () => ({
        props: {
            auth: { user: { name: 'Maya' } },
            team: { id: 'one', name: 'Studio' },
            teams: [{ id: 'one', role: 'owner' }],
        },
    }),
}));

function page(loopback: boolean, verified: boolean, max: 'read' | 'deploy' | 'admin' = 'admin') {
    const container = document.createElement('div');
    container.innerHTML = renderToStaticMarkup(
        <Authorize
            nonce="nonce"
            client_name="Claude Code"
            redirect_host={loopback ? 'localhost:52341' : 'claude.ai'}
            loopback={loopback}
            verified={verified}
            max_scope={max}
        />,
    );
    return container;
}

it('warns about terminal callbacks and defaults to Read', () => {
    const view = page(true, false);
    expect(view.textContent).toContain('Only allow this if you just started it from your own terminal.');
    expect(view.textContent).toContain('Unverified app');
    expect(view.querySelector<HTMLInputElement>('input:checked')?.value).toBe('read');
});
it('marks trusted metadata clients and omits the terminal warning for web apps', () => {
    const view = page(false, true);
    expect(view.textContent).toContain('Verified');
    expect(view.textContent).toContain('claude.ai');
    expect(view.textContent).not.toContain('own terminal');
});

it('shows only the access the app asked for, and how to give more', () => {
    const choices = (view: Element) =>
        Array.from(view.querySelectorAll<HTMLInputElement>('input[type=radio]'), (input) => input.value);
    const read = page(true, false, 'read');
    expect(choices(read)).toEqual(['read']);
    expect(read.textContent).toContain('Claude Code asked for Read only. To allow more, start again from the app.');
    const deploy = page(true, false, 'deploy');
    expect(choices(deploy)).toEqual(['read', 'deploy']);
    expect(deploy.textContent).toContain('asked for Deploy at most.');
    const admin = page(true, false);
    expect(choices(admin)).toEqual(['read', 'deploy', 'admin']);
    expect(admin.textContent).not.toContain('start again from the app');
});
