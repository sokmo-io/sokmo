// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vite-plus/test';

import type { SokmoBefore } from '@/types/sokmoBefore';

import { BeforeQuestion } from './BeforeQuestion';

const sent = vi.hoisted(() => ({ post: vi.fn(), delete: vi.fn() }));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    useForm: (data: object) => ({
        data,
        errors: {},
        processing: false,
        post: (url: string) => sent.post(url, data),
        delete: sent.delete,
    }),
}));

function show(before: Partial<SokmoBefore>) {
    const box = document.body.appendChild(document.createElement('div'));
    const all = { key: 'SHA256:old', sites: 0, removed: null, refusal: null, ...before };
    act(() => createRoot(box).render(<BeforeQuestion server={{ id: 'one' }} before={all} />));
    return box;
}

it('says what another Sokmo loses, and sends the key that the page was about', () => {
    const box = show({ sites: 2 });
    expect(box.textContent).toContain('it loses this server as soon as you connect it here');
    expect(box.textContent).toContain('2 sites are still on it');
    expect(sent.post).not.toHaveBeenCalled();
    act(() => box.querySelector<HTMLButtonElement>('button[type=submit]')!.click());
    expect(sent.post).toHaveBeenCalledWith('/servers/one/reconnect', { key: 'SHA256:old' });
});

it('names the server that the team removed', () => {
    const box = show({ removed: { name: 'web-1', at: '2025-12-30T10:00:00Z' } });
    expect(box.textContent).toContain('removed it from this Sokmo on 30 Dec 2025, when its name was web-1.');
    expect(box.textContent).not.toContain('still on it');
    expect(box.textContent).not.toContain('cannot tell');
});

it('offers only another server when this one cannot be connected', () => {
    const box = show({ refusal: 'This machine is in Sokmo already, as web-1.' });
    expect(box.textContent).toContain('as web-1');
    expect(box.querySelector('button[type=submit]')).toBeNull();
    act(() => box.querySelector('button')!.click());
    expect(sent.delete).toHaveBeenCalledWith('/servers/one/found');
});
