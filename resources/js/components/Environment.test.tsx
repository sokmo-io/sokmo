// @vitest-environment happy-dom
import { http, router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';
import { EnvironmentPanel as Environment } from '@/pages/Sites/Environment';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    usePage: () => ({ url: '/sites/site/environment', props: {} }),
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
