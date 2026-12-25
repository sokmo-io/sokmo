// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { Dialog } from './Dialog';

let root: Root;
const back = vi.fn();

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
    back.mockReset();
});

const show = (first: boolean | null, second: boolean) =>
    act(() =>
        root.render(
            <>
                {first !== null && (
                    <Dialog key="first" open={first} onClose={() => {}} title="First" closeButton>
                        <button type="button">Go on</button>
                    </Dialog>
                )}
                <Dialog key="second" open={second} onClose={back} title="Second" closeButton />
            </>,
        ),
    );
const titled = (title: string) =>
    Array.from(document.querySelectorAll('dialog')).find((item) => item.querySelector('h2')?.textContent === title)!;

it('shows one dialog at a time, and the first again after the second', () => {
    show(true, false);
    const first = titled('First');
    first.querySelectorAll('button')[1].focus();
    show(true, true);
    const second = titled('Second');
    expect(first.hasAttribute('data-behind')).toBe(true);
    expect(second.hasAttribute('data-next-step')).toBe(true);
    expect(second.hasAttribute('data-behind')).toBe(false);

    act(() => second.querySelector<HTMLButtonElement>('[aria-label=Back]')!.click());
    expect(back).toHaveBeenCalledOnce();
    show(true, false);
    expect(first.hasAttribute('data-behind')).toBe(false);
    expect(first.open).toBe(true);
    expect(document.activeElement?.textContent).toBe('Go on');
});

it('is an ordinary dialog again when the first one goes away', () => {
    show(true, true);
    show(null, true);
    const second = titled('Second');
    expect(second.open).toBe(true);
    expect(second.hasAttribute('data-next-step')).toBe(false);
    expect(second.querySelector('[aria-label=Close]')).not.toBeNull();
});
