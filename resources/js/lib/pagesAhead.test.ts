// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { watchPagesAhead } from './pagesAhead';

type Listener = (event: { detail: object }) => void;
const { listeners, flushAll, loaded } = vi.hoisted(() => ({
    listeners: new Map<string, (event: { detail: object }) => void>(),
    flushAll: vi.fn(),
    loaded: vi.fn(),
}));
vi.mock('@inertiajs/react', () => ({
    router: {
        flushAll,
        on: (name: string, listener: Listener) => {
            listeners.set(name, listener);
            return () => listeners.delete(name);
        },
    },
}));
vi.mock('../pages/Error.tsx', () => {
    loaded();
    return { default: () => null };
});

let stop: () => void;
beforeEach(() => {
    flushAll.mockClear();
    stop = watchPagesAhead();
});
afterEach(() => stop());

it('loads the code of a page that was fetched ahead', async () => {
    listeners.get('prefetched')!({ detail: { response: { data: JSON.stringify({ component: 'Error' }) } } });
    await vi.waitFor(() => expect(loaded).toHaveBeenCalledOnce());
});

it('leaves a page that it does not know to the click', () => {
    expect(() =>
        listeners.get('prefetched')!({ detail: { response: { data: { component: 'Nowhere' } } } }),
    ).not.toThrow();
});

it('forgets the pages fetched ahead once something was changed', () => {
    listeners.get('finish')!({ detail: { visit: { method: 'get' } } });
    expect(flushAll).not.toHaveBeenCalled();
    listeners.get('finish')!({ detail: { visit: { method: 'post', async: true } } });
    expect(flushAll).toHaveBeenCalledOnce();
});
