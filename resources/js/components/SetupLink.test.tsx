// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import SetupLink from '@/pages/Auth/SetupLink';

import { clearToasts } from './Toast';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => ({ flash: {} }),
}));

let root: Root;

beforeEach(async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
    await act(async () => root.render(<SetupLink docker={false} />));
});

afterEach(() => {
    act(() => {
        root.unmount();
        clearToasts();
    });
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

it('says how to get a private link that works, and leads to the sign-in', () => {
    expect(document.querySelector('h1')?.textContent).toBe('This link no longer works');
    const commands = [...document.querySelectorAll('code')].map((command) => command.textContent);
    expect(commands).toEqual(['sudo cat /root/sokmo-setup-link', 'curl -fsSL https://sokmo.io/install.sh | sudo bash']);
    expect(document.body.textContent).toContain(
        'It prints a link only while there is no account yet. Otherwise, sign in.',
    );
    const signIn = [...document.querySelectorAll('a')].find((link) => link.textContent?.trim() === 'Sign in');
    expect(signIn?.getAttribute('href')).toBe('/login');
});

it('says when the browser does not let it copy a command', async () => {
    vi.stubGlobal('navigator', { clipboard: { writeText: () => Promise.reject(new Error('blocked')) } });
    const copy = [...document.querySelectorAll('button')].filter((button) =>
        button.textContent?.includes('Copy command'),
    );
    expect(copy).toHaveLength(2);
    await act(async () => copy[0].click());
    expect(document.body.textContent).toContain('Select the text and copy it by hand.');
});

it('leads to the log of the container when the panel runs in Docker', async () => {
    const container = document.createElement('div');
    const root = createRoot(container);
    await act(async () => root.render(<SetupLink docker />));
    expect([...container.querySelectorAll('code')].map((command) => command.textContent)).toEqual([
        'docker restart sokmo',
        'docker logs -f --tail 5 sokmo',
    ]);
    expect(container.textContent).not.toContain('installer');
    await act(async () => root.unmount());
});
