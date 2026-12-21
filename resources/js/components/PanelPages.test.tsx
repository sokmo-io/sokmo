// @vitest-environment happy-dom
import { HttpResponseError } from '@inertiajs/core';
import { http, router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import Audit from '@/pages/Audit/Index';
import ErrorPage from '@/pages/Error';
import Authorize from '@/pages/OAuth/Authorize';
import Notifications from '@/pages/Settings/Notifications';
import { DeployDialog, previewDeploy } from './deploy/DeployDialog';
import { RepositoryPicker } from './SiteSource';

const page = vi.hoisted(() => ({
    url: '/settings/notifications',
    flash: {} as { secret?: string },
    props: {
        auth: { user: { name: 'Ada' } },
        team: { id: 'active' },
        teams: [{ id: 'active', name: 'Team', role: 'admin' }],
    },
}));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => page,
    usePoll: () => ({ start: vi.fn(), stop: vi.fn() }),
}));

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    vi.useRealTimers();
    page.flash = {};
    page.url = '/settings/notifications';
});

function click(label: string) {
    const button = Array.from(document.querySelectorAll('button')).find((item) => item.textContent?.trim() === label);
    act(() => button!.click());
}

it('keeps a webhook secret in the card across polls until dismissed and accepts a rotation', () => {
    function render(secret?: string) {
        page.flash = { secret };
        act(() =>
            root.render(<Notifications channels={[]} event_types={[]} deliveries={[]} channel_types={[]} can_manage />),
        );
    }
    render();
    render('first-secret');
    render();
    expect(document.body.textContent).toContain('first-secret');
    click('I have copied it');
    render();
    expect(document.body.textContent).not.toContain('first-secret');
    render('rotated-secret');
    expect(document.body.textContent).toContain('rotated-secret');
    click('I have copied it');
    expect(document.querySelector('#secret-title')).toBeNull();
});

it('keeps the Diary chart independent of results and resets pagination when filters change', async () => {
    vi.useFakeTimers();
    const get = vi.spyOn(router, 'get').mockImplementation(() => {});
    page.url = '/audit?actor=agent';
    const entry = {
        id: 7,
        actor_type: 'agent' as const,
        actor_name: 'Builder',
        action: 'site.deploy',
        target: 'shop',
        result: 'failed',
        created_at: '2026-12-21T10:00:00Z',
    };
    const activity = [{ date: '2026-12-21', total: 345, bad: 2 }];
    const next = '/audit?actor=agent&cursor=older';
    act(() => root.render(<Audit entries={[entry]} activity={activity} next_page={next} />));
    expect(document.body.textContent).toContain('345 entries');
    click('Load older');
    expect(get).toHaveBeenCalledWith(
        next,
        {},
        expect.objectContaining({ only: ['entries', 'next_page'], preserveScroll: true, preserveUrl: true }),
    );
    click('Denied');
    const input = document.querySelector('input[type=search]')!;
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, 'old site');
        input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    await act(async () => {
        await vi.advanceTimersByTimeAsync(300);
    });
    expect(get).toHaveBeenLastCalledWith(
        '/audit',
        { actor: 'agent', result: 'denied', q: 'old site' },
        expect.objectContaining({ reset: ['entries'], replace: true }),
    );
    act(() => root.render(<Audit entries={[]} activity={activity} next_page={null} />));
    expect(document.body.textContent).toContain('Nothing matches');
    expect(document.body.textContent).not.toContain('Load older');
    click('Clear the filters');
    await act(async () => {
        await vi.advanceTimersByTimeAsync(1);
    });
    expect(get).toHaveBeenLastCalledWith('/audit', {}, expect.objectContaining({ reset: ['entries'] }));
});

it('shows the request ID beside a server error', () => {
    act(() => root.render(<ErrorPage error={{ status: 500, message: 'Server error' }} request_id="req-123" />));
    expect(document.body.textContent).toContain('Error 500');
    expect(document.body.textContent).toContain('req-123');
});

it('lists every consent error even when the workspace selector is hidden', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    act(() =>
        root.render(
            <Authorize
                client_name="Client"
                nonce="abc"
                verified
                loopback={false}
                redirect_host="app.test"
                max_scope="read"
            />,
        ),
    );
    click('Allow');
    act(() => {
        post.mock.calls[0][2]!.onError?.({
            nonce: 'Expired request',
            team_id: 'Invalid workspace',
            scope: 'Invalid access',
        });
    });
    const alert = document.querySelector('[role=alert]');
    for (const text of ['Expired request', 'Invalid workspace', 'Invalid access'])
        expect(alert?.textContent).toContain(text);
});

it('uses the panel client for deployment previews and reports revoked access', async () => {
    const request = vi
        .spyOn(http.getClient(), 'request')
        .mockRejectedValue(new HttpResponseError('Forbidden', { status: 403, headers: {}, data: '' }));
    act(() => root.render(<DeployDialog />));
    await act(async () => previewDeploy('shop', 'abc'));
    expect(request).toHaveBeenCalledWith(expect.objectContaining({ method: 'get', url: '/sites/shop/deploy?sha=abc' }));
    expect(document.body.textContent).toContain('no longer have deploy access');
});

it('retains GitHub rate-limit feedback through the panel client', async () => {
    vi.useFakeTimers();
    const request = vi
        .spyOn(http.getClient(), 'request')
        .mockRejectedValue(new HttpResponseError('Slow down', { status: 429, headers: {}, data: '' }));
    act(() => root.render(<RepositoryPicker choose={vi.fn()} />));
    await act(async () => {
        await vi.advanceTimersByTimeAsync(1);
    });
    expect(request).toHaveBeenCalledWith(expect.objectContaining({ method: 'get', url: '/sites/create/repositories' }));
    expect(document.body.textContent).toContain('GitHub limited access');
});
