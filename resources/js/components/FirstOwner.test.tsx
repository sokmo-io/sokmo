// @vitest-environment happy-dom
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';

import Owner from '@/pages/Auth/Owner';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    usePage: () => ({ url: '/setup', props: {} }),
}));

it('tells a password manager which password to save for which name', () => {
    const page = document.createElement('div');
    page.innerHTML = renderToStaticMarkup(<Owner />);
    const fields = [...page.querySelectorAll('input')].map((field) => [field.name, field.autocomplete]);
    expect(fields).toEqual([
        ['name', 'name'],
        ['email', 'username'],
        ['team', 'organization'],
        ['password', 'new-password'],
        ['password_confirmation', 'new-password'],
    ]);
});
