// @vitest-environment happy-dom
import { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import About from '@/pages/Settings/About';
import type { AboutPageProps } from '@/types/pages';

type Options = Partial<Record<'onError' | 'onNetworkError' | 'onHttpException', () => void>>;
const { put, optimistic, notify } = vi.hoisted(() => {
    const put = vi.fn();
    return { put, optimistic: vi.fn(() => ({ put })), notify: vi.fn() };
});
vi.mock('@inertiajs/react', () => ({
    router: { optimistic },
    useForm: () => ({ processing: false }),
    usePage: () => ({ props: { panel_version: '0.1.0' } }),
}));
vi.mock('@/lib/toasts', async (original) => ({ ...(await original<object>()), notify }));
vi.mock('@/layouts/SettingsLayout', () => ({ SettingsLayout: ({ children }: { children: ReactNode }) => children }));
vi.mock('@/components/PanelUpdate', () => ({
    usePanelUpdate: (update: unknown) => ({ update, active: false, away: false }),
}));

const updates = {
    release: null,
    security: null,
    checked_at: null,
    check_error: null,
    check_daily: true,
    updater_installed: true,
    last: null,
};

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() => root.render(<About updates={updates} />));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.clearAllMocks();
    vi.unstubAllGlobals();
});

it('moves the daily check at once, and says so when it could not be saved', () => {
    act(() => document.querySelector<HTMLElement>('[role=switch]')!.click());
    const change = (optimistic.mock.calls as unknown as [[(props: AboutPageProps) => AboutPageProps]])[0][0];
    expect(change({ updates })).toEqual({ updates: { ...updates, check_daily: false } });
    const [url, data, options] = put.mock.calls[0] as [string, object, Options];
    expect([url, data]).toEqual(['/settings/about/checks', { check_daily: false }]);
    expect(notify).not.toHaveBeenCalled();
    // Without an answer nobody knows whether it was saved. panelConnection.ts says so, for every change.
    options.onNetworkError?.();
    options.onHttpException?.();
    expect(notify).not.toHaveBeenCalled();
    options.onError?.();
    expect(notify).toHaveBeenCalledWith('error', expect.stringContaining('back where it was'));
});

it('says that the state of an update from a newer version is unknown', () => {
    const last = { ...updates, last: { status: 'unknown', from_version: 'v0.1.0', to_version: 'v0.2.0' } };
    act(() => root.render(<About updates={last as unknown as AboutPageProps['updates']} />));
    expect(document.body.textContent).toContain('Update from v0.1.0 to v0.2.0: Unknown.');
});

it('links to what the panel sends out and what it keeps', () => {
    const links = [...document.querySelectorAll('a')].map((link) => link.getAttribute('href'));
    expect(links).toContain('https://github.com/sokmo-io/sokmo/blob/main/docs/connections.md');
    expect(links).toContain('https://github.com/sokmo-io/sokmo/blob/main/docs/data.md');
    expect(links).not.toContain('/licences.txt');

    act(() => root.render(<About updates={updates} licences />));
    expect(document.querySelector('a[href="/licences.txt"]')!.textContent).toContain('Licences of all parts');
});
