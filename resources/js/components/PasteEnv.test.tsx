// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { PasteEnv } from './PasteEnv';

const mock = vi.hoisted(() => ({ post: vi.fn(), request: vi.fn() }));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<object>()),
    router: { post: mock.post, on: () => () => {} },
}));
vi.mock('@/lib/panelHttp', async (original) => ({ ...(await original<object>()), panelJson: mock.request }));

let root: Root;
const text = () => document.body.textContent ?? '';
const press = (label: string) =>
    act(async () =>
        [...document.querySelectorAll('button')].find((item) => item.textContent?.includes(label))!.click(),
    );
const box = (label: string) =>
    [...document.querySelectorAll('label')]
        .find((item) => item.textContent?.startsWith(label))
        ?.querySelector<HTMLInputElement>('input[type="checkbox"]');
const tick = (label: string) => act(async () => box(label)!.click());
const saved = () => mock.post.mock.lastCall![1].entries.map(({ key }: { key: string }) => key);

async function compare(keys: { key: string; state: string; hold?: string }[], remoteDatabase = false, php = false) {
    mock.request.mockResolvedValue({ keys });
    await act(async () =>
        root.render(
            <PasteEnv
                siteId="shop"
                open
                initial={keys.map(({ key }) => `${key}=laptop`).join('\n')}
                live
                remoteDatabase={remoteDatabase}
                php={php}
                healthPath="/up"
                onClose={vi.fn()}
            />,
        ),
    );
    await press('Check');
}

const appKey = { key: 'APP_KEY', state: 'changed', hold: 'With another key, the app can’t read it.' };

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.clearAllMocks();
});

it('takes a key that Sokmo held back only by its own box', async () => {
    await compare([{ key: 'MAIL_MAILER', state: 'changed' }, appKey]);
    expect(box('Changed')!.checked).toBe(true);
    await tick('Changed');
    expect(box('MAIL_MAILER')!.checked).toBe(false);
    await tick('Changed');
    await press('Save 1 key');
    expect(saved()).toEqual(['MAIL_MAILER']);

    await tick('APP_KEY');
    expect(text()).toContain(appKey.hold);
    await press('Save 2 keys');
    expect(saved()).toEqual(['MAIL_MAILER', 'APP_KEY']);
    await tick('Changed');
    expect(box('APP_KEY')!.checked).toBe(true);
});

it('has no box for a group in which every key is held back', async () => {
    await compare([{ key: 'MAIL_MAILER', state: 'new' }, appKey]);
    expect(text()).toContain('Changed 1');
    expect(box('Changed')).toBeUndefined();
    expect(box('New')).toBeDefined();
});

it('warns before the address of a database on another server is replaced', async () => {
    const address = { key: 'DATABASE_URL', state: 'changed', hold: 'Sokmo sets this.' };
    await compare([address], true);
    expect(text()).not.toContain('ends the access to the old database');
    await tick('DATABASE_URL');
    expect(text()).toContain('ends the access to the old database');
    expect(text()).not.toContain('keeps that access');
});

it('says when a PHP app keeps the access to its old database', async () => {
    await compare([{ key: 'DATABASE_URL', state: 'changed', hold: 'Sokmo sets this.' }], true, true);
    await tick('DATABASE_URL');
    expect(text()).toContain('The app keeps that access while DB_URL or another DB_ key still leads there.');
});
