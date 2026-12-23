// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import type { ServerDetail, SiteUnit } from '@/types/models';

import { RemoveServerButton } from './RemoveServer';

const remove = vi.fn();
vi.mock('@inertiajs/react', async () => {
    const { useState } = await import('react');
    return {
        usePage: () => ({ props: { errors: {} } }),
        useForm: (start: Record<string, string>) => {
            const [data, setData] = useState(start);
            return {
                data,
                errors: {},
                processing: false,
                setData: (key: string, value: string) => setData({ ...data, [key]: value }),
                reset: () => setData(start),
                clearErrors: () => {},
                delete: (url: string) => remove(url, data),
            };
        },
        Link: 'a',
    };
});

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    remove.mockClear();
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

const server = (over: Partial<ServerDetail> = {}) =>
    ({ id: 's1', name: 'web-1', status: 'ready', provider: 'hetzner', role: 'app', ...over }) as ServerDetail;
const open = (value: ServerDetail, sites: SiteUnit[] = []) => {
    act(() => root.render(<RemoveServerButton server={value} sites={sites} disabled={false} />));
    press('Remove server');
};
const dialog = () => document.querySelector('dialog') as HTMLDialogElement;
const button = (name: string, inside: ParentNode = document) =>
    [...inside.querySelectorAll('button')].find((at) => at.textContent?.trim().startsWith(name));
const press = (name: string, inside?: ParentNode) => act(() => button(name, inside)?.click());
const type = (value: string) =>
    act(() => {
        const input = dialog().querySelector('input') as HTMLInputElement;
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set?.call(input, value);
        input.dispatchEvent(new Event('input', { bubbles: true }));
    });

it('shows what goes and what stays, then asks for the name', () => {
    open(server());
    expect(dialog().textContent).toContain('Sokmo forgets');
    expect(dialog().textContent).toContain('The server keeps running');
    expect(dialog().querySelector('input')).toBeNull();
    press('Continue', dialog());
    expect(remove).not.toHaveBeenCalled();
    expect(button('Remove server', dialog())?.disabled).toBe(true);
    type('web-2');
    expect(button('Remove server', dialog())?.disabled).toBe(true);
    type('web-1');
    press('Remove server', dialog());
    expect(remove).toHaveBeenCalledWith('/servers/s1', { confirmation: 'web-1' });
});

it('begins again at the picture', () => {
    open(server());
    press('Continue', dialog());
    type('web-1');
    press('Back', dialog());
    expect(dialog().textContent).toContain('Sokmo forgets');
    press('Cancel', dialog());
    press('Remove server');
    press('Continue', dialog());
    expect(dialog().querySelector('input')?.value).toBe('');
});

it('names the sites that go with a server that is silent', () => {
    const sites = ['a.test', 'b.test', 'c.test', 'd.test'].map((domain) => ({ id: domain, domain }) as SiteUnit);
    open(server({ unreachable_since: '2026-12-23T01:00:00Z' }), sites);
    expect(dialog().textContent).toContain('4 sites with all history');
    expect(dialog().textContent).toContain('a.test, b.test, c.test and 1 other');
    expect(dialog().textContent).toContain('The machine is left as it is');
});

it('asks once for a draft that nothing is connected to', () => {
    open(server({ status: 'waiting' }));
    expect(dialog().textContent).toContain('No machine is changed');
    press('Remove server', dialog());
    expect(remove).toHaveBeenCalledTimes(1);
});
