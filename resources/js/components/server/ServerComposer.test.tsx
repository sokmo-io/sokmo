// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import type { ServerComposer as Composer, ServerDetail } from '@/types/models';

import { ServerComposer } from './ServerComposer';

const mock = vi.hoisted(() => ({ put: vi.fn(), start: vi.fn(), stop: vi.fn() }));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    router: { put: mock.put },
    usePoll: () => mock,
}));

const composer: Composer = {
    version: '2.9.3',
    chosen: false,
    before: '2.9.2',
    newest: '2.9.4',
    sites: ['shop'],
    changing: null,
    error: null,
};
let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.clearAllMocks();
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});
const show = (more: Partial<Composer> = {}, { canManage = true, silent = false } = {}) =>
    act(() =>
        root.render(
            <ServerComposer
                server={{ id: 'web', name: 'fra-app-1' } as ServerDetail}
                composer={{ ...composer, ...more }}
                canManage={canManage}
                silent={silent}
            />,
        ),
    );
const text = () => document.body.textContent!;
const buttons = () => [...document.querySelectorAll('button')];

it('changes to the newest version or back to the one before', () => {
    show();
    expect(text()).toContain('shop builds with it');
    expect(text()).toContain('A change does not touch a running site.');
    act(() =>
        buttons()
            .find((one) => one.textContent?.startsWith('Update'))!
            .click(),
    );
    expect(mock.put).toHaveBeenLastCalledWith(
        '/servers/web/composer',
        { version: 'newest', shown: '2.9.4' },
        expect.anything(),
    );
    act(() =>
        buttons()
            .find((one) => one.textContent?.startsWith('Go back'))!
            .click(),
    );
    expect(mock.put).toHaveBeenLastCalledWith('/servers/web/composer', { version: '2.9.2' }, expect.anything());
});

it('locks both while it changes, and says to which version', () => {
    show({ changing: 'newest' });
    expect(text()).toContain('Changes to 2.9.4 now. Running sites do not notice.');
    expect(buttons().every((one) => one.disabled || one.getAttribute('aria-disabled') === 'true')).toBe(true);
    expect(mock.start).toHaveBeenCalled();
});

it('says what is wrong while it changes, which is no failure yet', () => {
    const note = 'The agent on fra-app-1 is newer than this Sokmo.';
    show({ changing: 'newest', error: note });
    expect(text()).toContain(note);
    expect(text()).not.toContain('The last change did not finish');
});

it('says why a change failed, but not while the next one runs', () => {
    show({ error: 'The download did not match its checksum.' });
    expect(text()).toContain('The last change did not finish');
    expect(text()).toContain('The download did not match its checksum.');
    // Otherwise the head draws a line of its own, which is longer than the others of the card.
    expect(document.querySelector('.card-header + .border-t')).not.toBeNull();
    show({ error: 'The download did not match its checksum.', changing: 'newest' });
    expect(text()).not.toContain('The last change did not finish');
});

it('offers no change to a reader, on a silent server or without another version', () => {
    show({}, { canManage: false });
    expect(buttons()).toHaveLength(0);
    show({}, { silent: true });
    expect(buttons()).toHaveLength(0);
    expect(text()).toContain('You can change it once the server answers again.');
    show({ before: null, newest: '2.9.3' });
    expect(buttons()).toHaveLength(0);
    expect(text()).toContain('in use, the newest');
});

it('says who decides about the version, and has one way back to the newest', () => {
    // Something newer is there: when it comes by itself.
    show();
    expect(text()).toContain(
        'Kept up to date by itself: a build looks for a newer one once a day. If you go back, it stays at that version.',
    );
    show({ newest: '2.9.3' });
    expect(text()).toContain('Kept up to date by itself. If you go back, it stays at that version.');
    show({ newest: '2.9.3', before: null });
    expect(text()).toContain('Kept up to date by itself. A change');

    // Also while nobody knows the newest one.
    for (const newest of ['2.9.4', null]) {
        show({ chosen: true, before: '2.9.4', version: '2.9.2', newest });
        expect(text()).toContain('Stays at 2.9.2, because somebody chose it.');
        expect(text()).not.toContain('by itself');
        const again = buttons().filter((one) => one.textContent?.startsWith('Keep up to date'));
        expect(again).toHaveLength(1);
        expect(buttons().some((one) => one.textContent?.startsWith('Update'))).toBe(false);
        act(() => again[0].click());
        expect(mock.put).toHaveBeenLastCalledWith(
            '/servers/web/composer',
            { version: 'newest', shown: newest },
            expect.anything(),
        );
    }
    show({ chosen: true, newest: null, changing: 'newest' });
    expect(text()).toContain('Changes to the newest version now.');
    show({ chosen: true }, { canManage: false });
    expect(buttons()).toHaveLength(0);
});
