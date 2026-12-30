// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { siteParts, siteTabVisit } from '@/lib/siteParts';
import { siteDetail } from '@/lib/siteTesting';

import { PartPicker } from './PartPicker';

const router = vi.hoisted(() => ({ visit: vi.fn() }));
vi.mock('@inertiajs/react', () => ({ router }));

const site = siteDetail({
    to_look_at: { deploy: false, backup: true, restore_test: false, worker: true, protection: false },
});

let host: HTMLElement;
let root: Root;
beforeEach(() => {
    (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    host = document.body.appendChild(document.createElement('div'));
    root = createRoot(host);
    act(() => root.render(<PartPicker name="shop" tab="logs" parts={siteParts(site)} visit={siteTabVisit} />));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    router.visit.mockClear();
});

const options = () => [...document.querySelectorAll<HTMLElement>('[role="option"]')];
const open = () => act(() => host.querySelector<HTMLElement>('[data-part]')!.click());
function type(text: string) {
    const input = document.querySelector<HTMLInputElement>('input[type="search"]')!;
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, text);
        input.dispatchEvent(new Event('input', { bubbles: true }));
    });
}

it('names the open page and says where else something needs a look', () => {
    expect(host.querySelector('[data-part]')?.textContent).toBe('Page: Logs2 in other pages');
});

it('lists every page and opens the chosen one', () => {
    open();
    expect(options()).toHaveLength(9);
    expect(options().find((option) => option.getAttribute('aria-selected') === 'true')?.textContent).toContain('Logs');
    act(() => options()[6].click());
    expect(router.visit).toHaveBeenCalledWith('/sites/shop/backups', expect.objectContaining({ preserveScroll: true }));
});

it.each([
    ['domain', 'Settings'],
    ['s3', 'Environment'],
    ['roll back', 'Deployments'],
    ['jobs', 'Queue'],
])('finds "%s" on %s', (text, label) => {
    open();
    type(text);
    expect(options()[0]?.textContent).toContain(label);
});

it.each(['php', 'memory_limit', 'upload'])('finds "%s" on PHP, for a site that runs it', (text) => {
    const php = siteParts({ ...site, runtime: 'php' });
    act(() => root.render(<PartPicker name="shop" tab="logs" parts={php} visit={siteTabVisit} />));
    open();
    type(text);
    expect(options()[0]?.textContent).toContain('PHP');
});
