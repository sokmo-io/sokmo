// @vitest-environment happy-dom
import { act, useState } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { Dialog } from '@/components/Dialog';

import { returnFocus, watchFocus } from './focus';

const { navigate } = vi.hoisted(() => ({ navigate: new Set<() => void>() }));
vi.mock('@inertiajs/react', () => ({
    router: {
        on: (_: string, listener: () => void) => {
            navigate.add(listener);
            return () => navigate.delete(listener);
        },
    },
}));

let root: Root;
let stop: () => void;
let setNames: (names: string[]) => void;
let setPage: (title: string) => void;

const button = (label: string) =>
    [...document.querySelectorAll<HTMLElement>('button')].find((item) => item.textContent === label)!;
const focused = () => document.activeElement?.id || document.activeElement?.textContent;
/** Lets the observer and the next frame run. */
const settled = () => act(() => new Promise<void>((done) => setTimeout(done, 40)));

/** Each row owns its dialog, as on Storage and Notifications, so both go away together. */
function Row({ name }: { name: string }) {
    const [open, setOpen] = useState(false);
    return (
        <li id={name}>
            <button type="button">Open {name}</button>
            <button type="button" onClick={() => setOpen(true)}>
                Delete
            </button>
            <Dialog open={open} onClose={() => setOpen(false)} title={`Delete ${name}?`}>
                <button type="button">Confirm {name}</button>
                <button type="button" onClick={() => setOpen(false)}>
                    Cancel {name}
                </button>
            </Dialog>
        </li>
    );
}

function App() {
    const [names, changeNames] = useState(['one', 'two', 'three']);
    const [title, setTitle] = useState('Keys');
    setNames = changeNames;
    setPage = setTitle;
    return (
        <>
            <a href="/">Home</a>
            <main id="main" tabIndex={-1}>
                <h1>{title}</h1>
                <section>
                    {names.length > 0 ? (
                        <ul>
                            {names.map((name) => (
                                <Row key={name} name={name} />
                            ))}
                        </ul>
                    ) : (
                        <>
                            <a href="https://example.com/guide" target="_blank" rel="noreferrer">
                                Read the guide
                            </a>
                            <button type="button">Add a key</button>
                        </>
                    )}
                </section>
                {title === 'Form' && <input id="first" autoFocus />}
            </main>
        </>
    );
}

const inRow = (name: string, label: string) =>
    [...document.querySelectorAll<HTMLElement>(`#${name} button`)].find((item) => item.textContent === label)!;

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    window.history.replaceState({}, '', '/keys');
    stop = watchFocus();
    root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() => root.render(<App />));
});

afterEach(() => {
    act(() => root.unmount());
    stop();
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

function visit(path: string, title: string) {
    act(() => setPage(title));
    window.history.pushState({}, '', path);
    act(() => navigate.forEach((listener) => listener()));
}

it.each([
    ['the next row', 'two', ['one', 'three'], 'three'],
    ['the previous row when it was the last', 'three', ['one', 'two'], 'two'],
])('moves to %s after a delete', async (_, gone, left, next) => {
    act(() => inRow(gone, 'Delete').focus());
    act(() => setNames(left));
    await settled();
    expect(document.activeElement).toBe(inRow(next, 'Delete'));
});

it('moves to the action of the empty state after the last delete', async () => {
    act(() => setNames(['one']));
    act(() => inRow('one', 'Delete').focus());
    act(() => setNames([]));
    await settled();
    expect(focused()).toBe('Add a key');
});

it('returns to the button that opened a dialog', async () => {
    act(() => inRow('two', 'Delete').focus());
    act(() => inRow('two', 'Delete').click());
    act(() => button('Confirm two').focus());
    act(() => button('Cancel two').click());
    await settled();
    expect(document.activeElement).toBe(inRow('two', 'Delete'));
});

it('moves to the next row when the dialog goes away with its row', async () => {
    act(() => inRow('two', 'Delete').focus());
    act(() => inRow('two', 'Delete').click());
    act(() => button('Confirm two').focus());
    act(() => setNames(['one', 'three']));
    await settled();
    expect(document.activeElement).toBe(inRow('three', 'Delete'));
});

it('waits for a button that is disabled while it works', async () => {
    const press = inRow('two', 'Delete') as HTMLButtonElement;
    act(() => press.focus());
    press.disabled = true;
    press.blur();
    await settled();
    press.disabled = false;
    await settled();
    expect(document.activeElement).toBe(press);
});

it('leaves focus alone after a click on an empty spot', async () => {
    act(() => inRow('two', 'Delete').focus());
    act(() => {
        inRow('two', 'Delete').blur();
        document.querySelector('h1')!.click();
        setNames(['one']);
    });
    await settled();
    expect(document.activeElement).toBe(document.body);
});

it('focuses the title of a new page, but not after a filter or tab change', () => {
    act(() => document.querySelector('a')!.focus());
    window.history.replaceState({}, '', '/keys?status=down');
    act(() => navigate.forEach((listener) => listener()));
    expect(focused()).toBe('Home');

    visit('/teams', 'Team');
    expect(focused()).toBe('Team');
    expect(document.querySelector('h1')!.tabIndex).toBe(-1);
});

it('leaves focus in the first field of a new page', () => {
    visit('/new', 'Form');
    expect(focused()).toBe('first');
});

it('focuses the new title once a dialog that was open closes', async () => {
    act(() => inRow('two', 'Delete').focus());
    act(() => inRow('two', 'Delete').click());
    visit('/teams', 'Team');
    act(() => button('Cancel two').click());
    await settled();
    expect(focused()).toBe('Team');
});

it('falls back to the title when nothing was used before', () => {
    returnFocus(null);
    expect(focused()).toBe('Keys');
});
