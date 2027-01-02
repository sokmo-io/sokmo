import { HttpNetworkError, HttpResponseError, type HttpClient } from '@inertiajs/core';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vite-plus/test';
import { panelConnected, watchPanelConnection, writesClient } from './panelConnection';
import { clearToasts, dismissToast, getToasts } from './toasts';
import { watchWorkspace } from './workspace';

const { events, visit, reload, clearHistory } = vi.hoisted(() => ({
    events: new EventTarget(),
    visit: vi.fn(),
    reload: vi.fn(),
    clearHistory: vi.fn(),
}));
vi.mock('@inertiajs/react', () => ({
    router: {
        on: (name: string, listener: EventListener) => {
            events.addEventListener(name, listener);
            return () => events.removeEventListener(name, listener);
        },
        visit,
        reload,
        clearHistory,
    },
}));
vi.mock('@/components/Toast', () => ({ clearToasts: vi.fn() }));

function fire(type: string, detail: unknown) {
    const event = new CustomEvent(type, { detail, cancelable: true });
    events.dispatchEvent(event);
    return event.defaultPrevented;
}

const append = vi.fn();
const remove = vi.fn();
const removeItem = vi.fn();
const postMessage = vi.fn();
const replace = vi.fn();
const tab = new EventTarget();

beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal('window', Object.assign(new EventTarget(), { setTimeout, clearTimeout }));
    vi.stubGlobal('document', {
        body: { prepend: append },
        querySelector: () => null,
        createElement: () => ({ append, remove, setAttribute: vi.fn() }),
    });
    vi.stubGlobal('location', { replace });
    vi.stubGlobal('localStorage', { removeItem });
    vi.stubGlobal(
        'BroadcastChannel',
        class {
            postMessage = postMessage;
            addEventListener = tab.addEventListener.bind(tab);
        },
    );
});
afterEach(() => {
    panelConnected();
    clearToasts();
    vi.useRealTimers();
    vi.unstubAllGlobals();
    vi.clearAllMocks();
});

watchPanelConnection();

it('suppresses upstream HTML and retries the requested GET', () => {
    const url = new URL('https://panel.test/sites');
    fire('start', { visit: { url, method: 'get' } });
    expect(fire('httpException', { response: { status: 502, headers: {}, data: '<h1>Gateway</h1>' } })).toBe(true);
    const button = append.mock.calls[0][0];
    expect(button.textContent).toBe('Try again');
    expect(append.mock.calls[1][0].textContent).toContain("Can't reach the Sokmo panel");
    expect(append.mock.calls[1][0].className).not.toMatch(/fixed|absolute/);
    fire('finish', { visit: { url } });
    button.onclick();
    expect(visit).toHaveBeenCalledWith(url);
    fire('success', {});
    expect(remove).toHaveBeenCalledOnce();
    vi.advanceTimersByTime(5000);
    expect(visit).toHaveBeenCalledOnce();
});

it('coalesces failed polls and never resends an interrupted write', () => {
    fire('start', { visit: { method: 'post', url: new URL('https://panel.test/sites/one/deploy') } });
    expect(fire('networkError', {})).toBe(true);
    fire('start', { visit: { method: 'get', async: true } });
    expect(fire('httpException', { response: { status: 200, headers: {}, data: '<p>Offline</p>' } })).toBe(true);
    vi.advanceTimersByTime(2000);
    expect(reload).toHaveBeenCalledOnce();
    expect(visit).not.toHaveBeenCalled();
    expect(
        fire('httpException', {
            response: { headers: { 'x-inertia': 'true' }, status: 403, data: { component: 'Error' } },
        }),
    ).toBe(false);
});

it('purges legacy recents, expires history and invalidates other tabs on logout and team changes', () => {
    watchWorkspace();
    expect(removeItem).toHaveBeenCalledWith('sokmo:recents');
    for (const path of ['/logout', '/teams', '/teams/other/switch']) {
        const change = { method: 'post', url: new URL(path, 'https://panel.test'), completed: true };
        fire('start', { visit: change });
        fire('finish', { visit: change });
    }
    expect(clearHistory).toHaveBeenCalledTimes(3);
    expect(postMessage).toHaveBeenCalledTimes(3);
    tab.dispatchEvent(new Event('message'));
    expect(document.body.hidden).toBe(true);
    expect(replace).toHaveBeenCalledWith('/');
});

it('lets Inertia render application errors and stops pending retries', () => {
    fire('networkError', {});
    const response = {
        status: 500,
        headers: { 'x-inertia': 'true' },
        data: { component: 'Error', props: { request_id: 'abc' } },
    };
    expect(fire('httpException', { response })).toBe(false);
    vi.advanceTimersByTime(5000);
    expect(reload).not.toHaveBeenCalled();
    expect(remove).toHaveBeenCalledOnce();
    for (const status of [502, 503, 504]) {
        expect(fire('httpException', { response: { ...response, status } })).toBe(true);
    }
});

it.each([419, 403])('offers a reload on a %i token mismatch without retrying the submission', (status) => {
    const confirm = vi.fn().mockReturnValueOnce(false).mockReturnValueOnce(true);
    Object.assign(window, { confirm, location: { reload } });
    const response = { headers: { 'x-csrf-error': 'token-mismatch' }, status };
    expect(fire('httpException', { response })).toBe(true);
    expect(confirm).toHaveBeenCalledOnce();
    expect(reload).not.toHaveBeenCalled();
    fire('httpException', { response });
    vi.advanceTimersByTime(5000);
    expect(reload).toHaveBeenCalledOnce();
    expect(append).not.toHaveBeenCalled();
});

describe('a write without an answer from Sokmo', () => {
    const url = new URL('https://panel.test/sites');
    const notes = () => getToasts().filter((toast) => !toast.leaving);
    const gateway = (status: number) => ({ status, headers: {}, data: '<h1>Gateway</h1>' });
    const noAnswer = () => new HttpNetworkError('Network error', url.href);

    /** What Inertia does with a request: the client first, then the event for what went wrong. */
    async function send(method: 'get' | 'post', answer: () => unknown, async = false) {
        fire('start', { visit: { method, url, async } });
        const client: HttpClient = { request: async () => answer() as never };
        try {
            fire('httpException', {
                response: { ...(await writesClient(client).request({ method, url: url.href })) },
            });
        } catch (error) {
            if (error instanceof HttpResponseError) fire('httpException', { response: { ...error.response } });
            else fire('networkError', { error });
        }
        fire('finish', { visit: { url } });
    }
    const fails = (error: () => Error) => () => {
        throw error();
    };

    it.each([
        ['no answer', fails(noAnswer)],
        ['a 500 of the web server', fails(() => new HttpResponseError('500', gateway(500)))],
        ['a 503 of the web server', fails(() => new HttpResponseError('503', gateway(503)))],
        ['a page that is not from Sokmo', () => gateway(200)],
    ])('stays in view with %s, and is never sent again', async (_, answer) => {
        await send('post', answer);
        expect(notes()).toHaveLength(1);
        expect(notes()[0].message).toBe(
            'Sokmo could not confirm this change. Check whether it is there before you try again.',
        );
        expect(notes()[0].message).not.toMatch(/fail|retrying/i);
        expect(append).not.toHaveBeenCalled();
        vi.advanceTimersByTime(60_000);
        // A later read that works.
        fire('success', {});
        expect(notes()).toHaveLength(1);
        expect(visit).not.toHaveBeenCalled();
        expect(reload).not.toHaveBeenCalled();
    });

    it('offers to read the page again, which keeps the message', async () => {
        await send('post', fails(noAnswer));
        const [note] = notes();
        expect(note.action?.label).toBe('Refresh');
        note.action?.onSelect(note.id);
        expect(reload).toHaveBeenCalledOnce();
        expect(notes()).toHaveLength(1);
    });

    it('goes when the person sends the same again or closes it, not with another change', async () => {
        await send('post', fails(noAnswer));
        fire('start', { visit: { method: 'put', url: new URL('https://panel.test/settings') } });
        expect(notes()).toHaveLength(1);
        fire('start', { visit: { method: 'post', url } });
        expect(notes()).toHaveLength(0);
        await send('post', fails(noAnswer));
        dismissToast(notes()[0].id);
        expect(notes()).toHaveLength(0);
    });

    it('shows once for two changes, and again after the person left the team', async () => {
        await send('post', fails(noAnswer));
        await send('post', fails(noAnswer));
        expect(notes()).toHaveLength(1);
        clearToasts();
        await send('post', fails(noAnswer));
        expect(notes()).toHaveLength(1);
    });

    it('is not blamed for a poll that fails while it runs', async () => {
        fire('start', { visit: { method: 'post', url } });
        await send('get', fails(noAnswer), true);
        expect(notes()).toHaveLength(0);
        expect(append.mock.calls[1][0].textContent).toContain("Can't reach the Sokmo panel");
    });

    it('leaves an error page of Sokmo itself to Inertia', async () => {
        const headers = { 'x-inertia': 'true' };
        await send(
            'post',
            fails(() => new HttpResponseError('500', { status: 500, headers, data: '{}' })),
        );
        expect(notes()).toHaveLength(0);
    });
});
