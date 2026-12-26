// @vitest-environment happy-dom
import { http, router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';
import { EnvironmentPanel as Environment } from '@/pages/Sites/Environment';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    usePage: () => ({ url: location.pathname + location.search, props: {} }),
}));

let root: Root;
const site = {
    id: 'site',
    name: 'demo',
    slug: 'demo',
    base_dir: '/home/app/demo',
    domain: 'demo.test',
    runtime: 'rust',
    status: 'up',
} as const;
const config = { key: 'APP_ENV', type: 'config' } as const;
const secret = { key: 'LEGACY', type: 'secret' } as const;
const response = { status: 200, headers: {}, data: JSON.stringify({ value: 'staging-private' }) };
function render(manage = true) {
    act(() => root.render(<Environment site={site} keys={[config, secret]} can_manage={manage} />));
}

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.useFakeTimers();
    history.replaceState(null, '', '/sites/site/environment');
    root = createRoot(document.body.appendChild(document.createElement('div')));
});

afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

const show = () => document.querySelector<HTMLButtonElement>('[aria-label="Show value of APP_ENV"]')!;
const visible = () => document.body.textContent?.includes('staging-private');

it('masks both types and only offers an eye for Config to managers', () => {
    render();
    expect(document.body.textContent?.match(/••••••••/g)).toHaveLength(2);
    expect(document.querySelector('[title="Secret: can be replaced, not read"]')).toBeTruthy();
    expect(document.querySelectorAll('[aria-label^="Show value"]')).toHaveLength(1);
    expect(show()).toBeTruthy();
    render(false);
    expect(show()).toBeNull();
    expect(document.querySelector('textarea')).toBeNull();
});

it('requests one value on demand, copies it, and clears it on toggle, timeout and tab hide', async () => {
    const request = vi.spyOn(http.getClient(), 'request').mockResolvedValue(response);
    const write = vi.spyOn(navigator.clipboard, 'writeText').mockResolvedValue();
    render();
    expect(request).not.toHaveBeenCalled();
    await act(async () => show().click());
    expect(request).toHaveBeenCalledWith(
        expect.objectContaining({
            method: 'post',
            url: '/sites/site/environment/reveal',
            data: { key: 'APP_ENV' },
        }),
    );
    expect(visible()).toBe(true);
    const copy = Array.from(document.querySelectorAll('button')).find((button) =>
        button.textContent?.includes('Copy value of APP_ENV'),
    );
    await act(async () => copy!.click());
    expect(write).toHaveBeenCalledWith('staging-private');
    act(() => document.querySelector<HTMLButtonElement>('[aria-label="Hide value of APP_ENV"]')!.click());
    expect(visible()).toBe(false);
    await act(async () => show().click());
    act(() => {
        vi.advanceTimersByTime(29_999);
    });
    expect(visible()).toBe(true);
    act(() => {
        vi.advanceTimersByTime(1);
    });
    expect(visible()).toBe(false);
    await act(async () => show().click());
    vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
    act(() => {
        document.dispatchEvent(new Event('visibilitychange'));
    });
    expect(visible()).toBe(false);
});

it('discards an in-flight value even when the tab has reopened', async () => {
    const deferred = Promise.withResolvers<typeof response>();
    const request = vi.spyOn(http.getClient(), 'request').mockReturnValue(deferred.promise);
    render();
    act(() => show().click());
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
    act(() => {
        document.dispatchEvent(new Event('visibilitychange'));
    });
    expect(request.mock.calls[0][0].signal?.aborted).toBe(true);
    hidden.mockReturnValue(false);
    await act(async () => deferred.resolve(response));
    expect(visible()).toBe(false);
});

it('requires a replacement for a Secret, and permits hiding a Config without a new value', () => {
    render();
    const change = (key: string) => document.querySelector<HTMLButtonElement>(`button[aria-label="Change ${key}"]`)!;
    const option = (type: string) => document.querySelector<HTMLInputElement>(`input[value="${type}"]`)!;
    act(() => change('LEGACY').click());
    expect(option('secret').checked).toBe(true);
    act(() => option('config').click());
    expect(document.querySelector('textarea')?.required).toBe(true);
    act(() =>
        document.querySelector<HTMLButtonElement>('dialog[open] button[type="button"]:not([aria-haspopup])')?.click(),
    );
    act(() => change('APP_ENV').click());
    act(() => option('secret').click());
    expect(document.querySelector('textarea')?.required).toBe(false);
    expect(document.body.textContent).toContain('Make secret');
});

it('defaults from both the key and URL, while keeping an explicit override for that key', () => {
    render();
    act(() =>
        Array.from(document.querySelectorAll('button'))
            .find((button) => button.textContent === 'Add')!
            .click(),
    );
    const key = document.querySelector<HTMLInputElement>('input[placeholder="ORDER_EXPORT_BUCKET"]')!;
    const value = document.querySelector('textarea')!;
    const selected = () => document.querySelector<HTMLInputElement>('input[name="type"]:checked')?.value;
    function enter(field: HTMLInputElement | HTMLTextAreaElement, text: string) {
        const prototype =
            field instanceof HTMLInputElement ? HTMLInputElement.prototype : HTMLTextAreaElement.prototype;
        act(() => {
            Object.getOwnPropertyDescriptor(prototype, 'value')!.set!.call(field, text);
            field.dispatchEvent(new Event('input', { bubbles: true }));
        });
    }
    enter(key, 'service_token');
    expect(selected()).toBe('secret');
    enter(key, 'proxy_url');
    expect(selected()).toBe('config');
    enter(value, 'https://user:pass@example.test');
    expect(selected()).toBe('secret');
    act(() => document.querySelector<HTMLInputElement>('input[value="config"]')!.click());
    enter(value, 'https://user:pass@example.test/path');
    expect(selected()).toBe('config');
    enter(key, 'redis_url');
    expect(selected()).toBe('secret');
});

it('describes show, hide and copy without exposing the value in a tip', async () => {
    vi.spyOn(http.getClient(), 'request').mockResolvedValue(response);
    render();
    const eye = show();
    const tip = () => document.querySelector('[role=tooltip]');
    act(() => eye.focus());
    expect(tip()?.textContent).toBe('Show value');
    await act(async () => eye.click());
    expect(tip()?.textContent).toBe('Hide value');
    const copy = Array.from(document.querySelectorAll('button')).find((button) =>
        button.textContent?.includes('Copy value of APP_ENV'),
    )!;
    act(() => copy.focus());
    expect(tip()?.textContent).toBe('Copy value');
    expect(copy.getAttribute('aria-describedby')).toBe(tip()?.id);
});

it('defaults to Save and restart for a live release and allows saving only', () => {
    act(() => root.render(<Environment site={{ ...site, release_sha: 'abc123' }} keys={[config]} can_manage />));
    act(() => document.querySelector<HTMLButtonElement>('[aria-label="Change APP_ENV"]')!.click());
    const choice = document.querySelector<HTMLInputElement>('dialog input[type="checkbox"]')!;
    const label = () => document.querySelector('dialog button[type="submit"] .grid > span:first-child')?.textContent;
    expect(choice.checked).toBe(true);
    expect(label()).toContain('Save and restart');
    act(() => choice.click());
    expect(label()?.trim()).toBe('Save');
});

it('always restarts a live site for a new address of its database on another server', () => {
    const url = { key: 'DATABASE_URL', type: 'secret' } as const;
    function open(release_sha?: string, runtime: 'rust' | 'php' = 'rust') {
        act(() =>
            root.render(
                <Environment site={{ ...site, release_sha, runtime }} keys={[url]} can_manage remoteDatabase />,
            ),
        );
        act(() => document.querySelector<HTMLButtonElement>('[aria-label="Change DATABASE_URL"]')!.click());
    }
    open('abc123');
    expect(document.querySelector('dialog input[type="checkbox"]')).toBeNull();
    expect(document.querySelector('dialog button[type="submit"]')?.textContent).toContain('Save and restart');
    expect(document.body.textContent).toContain('ends the access to the old database when /up answers');
    expect(document.body.textContent).not.toContain('DB_URL');
    open();
    expect(document.querySelector('dialog button[type="submit"]')?.textContent).not.toContain('restart');
    expect(document.body.textContent).toContain('The access to the old database ends when you save this.');
    // PHP can go on using it without this key.
    open('abc123', 'php');
    expect(document.body.textContent).toContain(
        'The app keeps that access while DB_URL or another DB_ key still leads there.',
    );
});

it('says which database the backups are of before another one is saved', () => {
    const keys = ['DATABASE_URL', 'DB_HOST', 'APP_NAME'].map((key) => ({ key, type: 'secret' }) as const);
    const says = (key: string, runtime: 'php' | 'rust', backedUp = true) => {
        act(() => root.render(<Environment site={{ ...site, runtime }} keys={keys} can_manage backedUp={backedUp} />));
        act(() => document.querySelector<HTMLButtonElement>(`[aria-label="Change ${key}"]`)!.click());
        return document.body.textContent!.includes('Sokmo backs up only the database that it made for this site.');
    };
    expect(says('DATABASE_URL', 'rust')).toBe(true);
    expect(says('DB_HOST', 'php')).toBe(true);
    expect(says('DB_HOST', 'rust')).toBe(false);
    expect(says('APP_NAME', 'php')).toBe(false);
    expect(says('DATABASE_URL', 'rust', false)).toBe(false);
});

it('shows progress, the plain save prompt, health and a retry without any values', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    function status(environment_status: 'saved' | 'pending' | 'failed' | 'applied', claimed = false) {
        act(() =>
            root.render(
                <Environment
                    site={{
                        ...site,
                        release_sha: 'abc123',
                        environment_status,
                        environment_claimed: claimed,
                        environment_restart: environment_status !== 'saved',
                        environment_error:
                            environment_status === 'failed' ? 'Restarted but /up returned HTTP 503.' : null,
                    }}
                    keys={[config]}
                    can_manage
                />,
            ),
        );
    }
    const button = (text: string) =>
        Array.from(document.querySelectorAll('button')).find((b) => b.textContent?.trim() === text);
    status('saved');
    act(() => button('Restart to apply')!.click());
    expect(post).toHaveBeenCalledWith('/sites/site/environment/apply', {}, expect.any(Object));
    status('pending');
    expect(document.body.textContent).toContain('Environment update queued');
    expect(button('Restart to apply')).toBeUndefined();
    status('pending', true);
    expect(document.body.textContent).toContain('Updating environment');
    status('failed');
    expect(document.querySelector('[role="alert"]')?.textContent).toContain('HTTP 503');
    act(() => button('Retry')!.click());
    expect(post).toHaveBeenCalledTimes(2);
    status('applied');
    expect(document.body.textContent).toContain('Environment applied');
    expect(document.body.textContent).toContain('/up returned HTTP 200');
    expect(button('Retry')).toBeUndefined();
});

const dialog = () => document.querySelector<HTMLDialogElement>('dialog[open]');
const link = (key: string) => history.replaceState(null, '', `/sites/site/environment?key=${key}`);
const type = (field: HTMLTextAreaElement, text: string) =>
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')!.set!.call(field, text);
        field.dispatchEvent(new Event('input', { bubbles: true }));
    });
const cancel = () =>
    act(() => [...dialog()!.querySelectorAll('button')].find((item) => item.textContent?.trim() === 'Cancel')!.click());

it('opens the editor with the name from a failed deploy, and the cursor in the value', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    link('STRIPE_KEY');
    render();
    expect(dialog()?.textContent).toContain('Add a key');
    expect(dialog()!.querySelector<HTMLInputElement>('input[placeholder]')!.value).toBe('STRIPE_KEY');
    expect(document.activeElement).toBe(dialog()!.querySelector('textarea'));
    type(dialog()!.querySelector('textarea')!, 'not-a-real-value');
    act(() => dialog()!.querySelector('form')!.requestSubmit());
    expect(post.mock.lastCall?.slice(0, 2)).toEqual([
        '/sites/site/environment',
        expect.objectContaining({ key: 'STRIPE_KEY', value: 'not-a-real-value' }),
    ]);
});

it('opens the own editor of a name that is there already', () => {
    link('LEGACY');
    render();
    expect(dialog()?.textContent).toContain('Secret: enter a new value to replace it.');
    expect(document.activeElement).toBe(dialog()!.querySelector('textarea'));
});

it('opens the editor from the address once', () => {
    link('STRIPE_KEY');
    render();
    cancel();
    expect(location.search).toBe('');
    render();
    expect(dialog()).toBeNull();
    act(() => root.unmount());
    root = createRoot(document.body.appendChild(document.createElement('div')));
    render();
    expect(dialog()).toBeNull();
    // Inertia writes the address once more after a first load.
    link('STRIPE_KEY');
    act(() => void document.dispatchEvent(new CustomEvent('inertia:navigate', { detail: {} })));
    expect(dialog()).toBeNull();
    expect(location.search).toBe('');
});

it('opens no editor for a person who may only look, nor for a name that cannot be one', () => {
    link('STRIPE_KEY');
    render(false);
    expect(document.querySelector('dialog')).toBeNull();
    expect(location.search).toBe('');
    for (const key of ['STRIPE-KEY', '1KEY', 'A%20B', 'A%3DB', '%3Cb%3E', '']) {
        act(() => root.unmount());
        root = createRoot(document.body.appendChild(document.createElement('div')));
        link(key);
        render();
        expect(dialog(), key).toBeNull();
    }
});

const pressIn = (where: ParentNode, label: string) =>
    act(() => [...where.querySelectorAll('button')].find((item) => item.textContent?.includes(label))!.click());

it('asks in the same dialog before a known APP_KEY goes, and keeps the value on the way back', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    link('APP_KEY');
    render();
    const area = () => dialog()!.querySelector('textarea')!;
    type(area(), 'entered-key');
    act(() => dialog()!.querySelector('form')!.requestSubmit());
    expect(post.mock.lastCall![1]).toMatchObject({ key: 'APP_KEY', replace_app_key: null });

    const refuse = (revision = 'first') =>
        act(() => {
            post.mock.lastCall![2]!.onError!({ replace_app_key: 'Confirm it.', app_key_revision: revision });
            post.mock.lastCall![2]!.onFinish!({} as never);
        });
    refuse();
    expect(document.querySelectorAll('dialog[open]')).toHaveLength(1);
    expect(dialog()?.textContent).toContain('Replace APP_KEY?');
    expect(dialog()?.textContent).toContain('everybody has to sign in again');
    expect(area().closest('.hidden')).toBeTruthy();
    expect(document.activeElement?.textContent).toContain('Back');

    pressIn(dialog()!, 'Back');
    expect(dialog()?.textContent).not.toContain('Replace APP_KEY?');
    expect(area().value).toBe('entered-key');
    expect(document.activeElement).toBe(area());

    act(() => dialog()!.querySelector('form')!.requestSubmit());
    expect(post.mock.lastCall![1]).toMatchObject({ replace_app_key: null });
    refuse();
    act(() => dialog()!.querySelector('form')!.requestSubmit());
    expect(post.mock.lastCall![1]).toMatchObject({ value: 'entered-key', replace_app_key: 'first' });
    expect(dialog()?.textContent).not.toContain('changed meanwhile');

    // Somebody else replaced the key while the question was open, so it is asked about the new one.
    pressIn(dialog()!, 'Back');
    act(() => dialog()!.querySelector('form')!.requestSubmit());
    refuse();
    act(() => dialog()!.querySelector('form')!.requestSubmit());
    refuse('second');
    expect(dialog()?.textContent).toContain('Replace APP_KEY?');
    expect(dialog()?.querySelector('[role=alert]')?.textContent).toContain('changed meanwhile');
    expect(document.activeElement?.textContent).toContain('Back');
    act(() => dialog()!.querySelector('form')!.requestSubmit());
    expect(post.mock.lastCall![1]).toMatchObject({ value: 'entered-key', replace_app_key: 'second' });

    // The next key starts without that answer.
    act(() => post.mock.lastCall![2]!.onFinish!({} as never));
    pressIn(dialog()!, 'Back');
    cancel();
    link('STRIPE_KEY');
    act(() => root.unmount());
    root = createRoot(document.body.appendChild(document.createElement('div')));
    render();
    type(area(), 'other');
    act(() => dialog()!.querySelector('form')!.requestSubmit());
    expect(post.mock.lastCall![1]).toMatchObject({ key: 'STRIPE_KEY', replace_app_key: null });
});

it('says that the server kept its APP_KEY until somebody decides', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    const title = 'The server has another APP_KEY';
    const show = (app_key_kept: boolean, can_manage = true) =>
        act(() =>
            root.render(
                <Environment
                    site={{ ...site, app_key_kept }}
                    keys={[{ key: 'APP_KEY', type: 'secret' }]}
                    can_manage={can_manage}
                />,
            ),
        );
    show(false);
    expect(document.body.textContent).not.toContain(title);
    show(true, false);
    expect(document.body.textContent).toContain(title);
    expect(document.body.textContent).not.toContain('Keep it');

    show(true);
    pressIn(document, 'Keep it');
    expect(post.mock.lastCall?.[0]).toBe('/sites/site/app-key/keep');
    act(() => post.mock.lastCall![2]!.onFinish!({} as never));
    pressIn(document, 'Replace it');
    expect(dialog()?.textContent).toContain('APP_KEY');
    expect(document.activeElement).toBe(dialog()!.querySelector('textarea'));
});
