// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import Allowed from '@/pages/OAuth/Allowed';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => ({ flash: {} }),
}));

const app = {
    nonce: 'once',
    client_name: 'Claude Code',
    redirect_host: 'localhost:52341',
    workspace: 'Studio',
    scope: 'deploy' as const,
};

let root: Root;
beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    vi.useRealTimers();
});

function tick(ms: number) {
    act(() => {
        vi.advanceTimersByTime(ms);
    });
}
const button = () => document.querySelector<HTMLButtonElement>('button')!;

it('says what was allowed, then leaves once by itself and clears itself from the history', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    const replace = vi.spyOn(router, 'replaceProp').mockImplementation(() => {});
    act(() => root.render(<Allowed app={app} />));
    expect(document.querySelector('h1')?.textContent).toBe('Access allowed');
    for (const text of ['Claude Code', 'Studio', 'Deploy', 'Taking you back to', 'localhost:52341']) {
        expect(document.body.textContent).toContain(text);
    }
    expect(document.body.textContent).not.toContain('Connected');

    tick(1400);
    expect(post).not.toHaveBeenCalled();
    tick(200);
    expect(post).toHaveBeenCalledOnce();
    expect(post.mock.calls[0].slice(0, 2)).toEqual(['/oauth/allowed', { nonce: 'once' }]);
    expect(replace).toHaveBeenCalledWith('app', null);

    // The cleared prop does not change what is on screen, and the button does not send it again.
    act(() => root.render(<Allowed app={null} />));
    act(() => button().click());
    expect(document.querySelector('h1')?.textContent).toBe('Access allowed');
    expect(post).toHaveBeenCalledOnce();
});

it('leaves at once when asked, and offers it again when the panel did not answer', () => {
    vi.spyOn(router, 'replaceProp').mockImplementation(() => {});
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    act(() => root.render(<Allowed app={app} />));
    act(() => button().click());
    tick(5000);
    expect(post).toHaveBeenCalledOnce();

    // The page says it itself, so nothing else does.
    let heard: unknown;
    act(() => void (heard = post.mock.calls[0][2]!.onNetworkError!(new Error('offline'))));
    expect(heard).toBe(false);
    expect(document.querySelector('[role=alert]')?.textContent).toContain('Try again');
    tick(5000);
    expect(post).toHaveBeenCalledOnce();
    act(() => button().click());
    expect(post).toHaveBeenCalledTimes(2);
});

it('speaks for itself after an error of the panel, but not when the page expired', () => {
    vi.spyOn(router, 'replaceProp').mockImplementation(() => {});
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    act(() => root.render(<Allowed app={app} />));
    act(() => button().click());
    const answer = (status: number, headers = {}) => {
        let heard: unknown;
        act(() => void (heard = post.mock.calls[0][2]!.onHttpException!({ status, headers, data: '' } as never)));
        return heard;
    };
    expect(answer(503)).toBe(false);
    expect(document.querySelector('[role=alert]')?.textContent).toContain('Try again');
    expect(answer(419, { 'x-csrf-error': 'token-mismatch' })).not.toBe(false);
});

it('waits for another click if Continue fails before the automatic return', () => {
    vi.spyOn(router, 'replaceProp').mockImplementation(() => {});
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    act(() => root.render(<Allowed app={app} />));
    act(() => button().click());
    act(() => void post.mock.calls[0][2]!.onNetworkError!(new Error('offline')));
    tick(2000);
    expect(post).toHaveBeenCalledOnce();
    expect(document.querySelector('[role=alert]')?.textContent).toContain('Try again');
    act(() => button().click());
    expect(post).toHaveBeenCalledTimes(2);
});

it('explains an unknown access and does not go on', () => {
    vi.spyOn(router, 'replaceProp').mockImplementation(() => {});
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    act(() => root.render(<Allowed app={{ ...app, scope: 'unknown' }} />));
    tick(5000);
    expect(post).not.toHaveBeenCalled();
    expect(document.body.textContent).toContain('This version of Sokmo does not know the access');
    expect(document.body.textContent).not.toContain('Access allowed');
    expect(document.body.textContent).not.toContain('Continue');
});

it('has nothing to send once it is over', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    act(() => root.render(<Allowed app={null} />));
    tick(5000);
    expect(document.querySelector('h1')?.textContent).toBe('Nothing left to do here');
    expect(document.querySelector('a[href="/agents"]')).not.toBeNull();
    expect(post).not.toHaveBeenCalled();
});
