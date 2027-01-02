// @vitest-environment happy-dom
import { act, useState } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { Dialog } from '@/components/Dialog';

import { useOpening, type Opened } from './useOpening';

interface Site {
    name: string;
    branch: string;
}

let root: Root;
/** The exits that are running. */
let exits: Array<() => void>;
/** The form that was shown last, as its request still knows it after the form is gone. */
let form: Opened;
const close = vi.fn();

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    exits = [];
    HTMLElement.prototype.getAnimations = () => [
        { finished: new Promise<void>((done) => exits.push(done)) } as unknown as Animation,
    ];
    close.mockReset();
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    Reflect.deleteProperty(HTMLElement.prototype, 'getAnimations');
    vi.unstubAllGlobals();
});

function Form({ site, ...opened }: { site: Site } & Opened) {
    form = opened;
    const [branch, setBranch] = useState(site.branch);
    return <input value={branch} onChange={(event) => setBranch(event.target.value)} />;
}

function Change({ site }: { site: Site | null }) {
    const { open, shown, round, opened } = useOpening(site, close);
    return (
        <Dialog open={open} onClose={opened.close} locked={opened.busy} title={`${shown?.name} on ${shown?.branch}`}>
            {shown && <Form key={round} site={shown} {...opened} />}
        </Dialog>
    );
}

const show = (site: Site | null) => act(() => root.render(<Change site={site} />));
const dialog = () => document.querySelector('dialog')!;
const title = () => dialog().querySelector('h2')?.textContent;
const input = () => dialog().querySelector('input')!;
const type = (value: string) =>
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input(), value);
        input().dispatchEvent(new Event('input', { bubbles: true }));
    });
const shop = { name: 'shop', branch: 'main' };
const blog = { name: 'blog', branch: 'live' };

it('keeps its words and what was typed while the dialog leaves', async () => {
    show(shop);
    type('next');
    show(null);
    expect(dialog().open).toBe(false);
    expect([title(), input().value]).toEqual(['shop on main', 'next']);
    await act(async () => exits.forEach((done) => done()));
    expect(dialog().textContent).toBe('');
});

it('starts fresh for another row while the last one leaves, in the same dialog', () => {
    show(shop);
    const before = dialog();
    type('next');
    show(null);
    show(blog);
    expect(dialog()).toBe(before);
    expect(dialog().open).toBe(true);
    expect([title(), input().value]).toEqual(['blog on live', 'live']);
});

it('follows the page, but not while its request runs', () => {
    show(shop);
    show({ ...shop, branch: 'trunk' });
    expect(title()).toBe('shop on trunk');
    act(() => form.setBusy(true));
    // The page with the answer comes first, then the dialog closes.
    show({ ...shop, branch: 'next' });
    expect(title()).toBe('shop on trunk');
    show(null);
    act(() => form.setBusy(false));
    expect(title()).toBe('shop on trunk');
});

it('is not closed or locked by the request of an earlier opening', () => {
    show(shop);
    const first = form;
    act(() => first.setBusy(true));
    show(null);
    show(blog);
    expect(form.busy).toBe(false);
    act(() => form.setBusy(true));
    act(() => {
        first.close();
        first.setBusy(false);
    });
    expect(close).not.toHaveBeenCalled();
    expect(form.busy).toBe(true);
    act(() => form.close());
    expect(close).toHaveBeenCalledOnce();
});
