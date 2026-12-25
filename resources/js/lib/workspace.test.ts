import { beforeEach, expect, it, vi } from 'vite-plus/test';
import { watchWorkspace } from './workspace';

const { events, clearHistory } = vi.hoisted(() => ({ events: new EventTarget(), clearHistory: vi.fn() }));
vi.mock('@inertiajs/react', () => ({
    router: {
        on: (name: string, listener: EventListener) => {
            events.addEventListener(name, listener);
            return () => events.removeEventListener(name, listener);
        },
        clearHistory,
    },
}));
vi.mock('@/components/Toast', () => ({ clearToasts: vi.fn() }));
vi.mock('./panelConnection', () => ({ panelConnected: vi.fn() }));

const fire = (type: string, detail: unknown) => events.dispatchEvent(new CustomEvent(type, { detail }));
const postMessage = vi.fn();

beforeEach(() => {
    vi.stubGlobal('window', new EventTarget());
    vi.stubGlobal('localStorage', { removeItem: vi.fn() });
    vi.stubGlobal(
        'BroadcastChannel',
        class {
            postMessage = postMessage;
            addEventListener = vi.fn();
        },
    );
});

let visits = 0;
/** Sends a form and gets a page, or no page because the form was refused. */
function send(path: string, component?: string, method = 'post') {
    const url = new URL(path, 'https://panel.test');
    const visit = { id: `visit-${++visits}`, method, url, completed: false };
    fire('start', { visit });
    fire('success', { page: { component: 'Overview' }, visitId: 'a poll' });
    if (component) fire('success', { page: { component }, visitId: visit.id });
    // Also for a refused form.
    visit.completed = true;
    fire('finish', { visit });
}

it('tells other tabs about an invitation only when it was accepted', () => {
    watchWorkspace();
    for (const path of ['/invitation', '/invitation/account', '/invitation/replacement']) {
        // It has expired, or somebody took it back: the same page again.
        send(path, 'Auth/Invitation');
        send(path, 'Error');
        send(path);
        // The address has an account already.
        send(path, 'Auth/Login');
        send(path, 'Auth/Invitation', 'put');
    }
    // Opening the link changes nothing yet.
    send('/invitation/link', 'Auth/Invitation');
    expect(postMessage).not.toHaveBeenCalled();

    send('/invitation', 'Overview');
    expect(postMessage).toHaveBeenCalledOnce();
    send('/invitation/account', 'Overview');
    expect(postMessage).toHaveBeenCalledTimes(2);
    send('/invitation/account', 'Overview', 'put');
    expect(postMessage).toHaveBeenCalledTimes(3);
    send('/invitation/replacement', 'Overview');
    expect(postMessage).toHaveBeenCalledTimes(4);
});
