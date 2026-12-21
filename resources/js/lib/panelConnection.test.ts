import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';
import { panelConnected, watchPanelConnection } from './panelConnection';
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
