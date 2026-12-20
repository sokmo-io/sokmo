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

function page(loopback: boolean, verified: boolean) {
    const container = document.createElement('div');
    container.innerHTML = renderToStaticMarkup(
        <Authorize
            nonce="nonce"
            client_name="Claude Code"
            redirect_host={loopback ? 'localhost:52341' : 'claude.ai'}
            loopback={loopback}
            verified={verified}
            max_scope="admin"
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
