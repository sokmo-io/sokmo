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
    vi.restoreAllMocks();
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

/** A finger on the sheet of a phone. */
function finger(sheet: HTMLElement) {
    const at = (type: string, y: number) => {
        const touch = new Touch({ target: sheet, identifier: 1, clientX: 100, clientY: y });
        const on = type === 'touchend' ? { changedTouches: [touch] } : { touches: [touch] };
        act(() => void sheet.dispatchEvent(new TouchEvent(type, { bubbles: true, ...on })));
    };
    return at;
}
const phone = () =>
    vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener() {}, removeEventListener() {} }));

it('takes a sheet that still opens from where it is', () => {
    phone();
    show(true, false);
    const sheet = titled('First');
    // Halfway up: what the browser reports during the transition.
    const style = window.getComputedStyle.bind(window);
    vi.spyOn(window, 'getComputedStyle').mockImplementation((element) =>
        element === sheet ? ({ transform: 'matrix(1, 0, 0, 1, 0, 200)' } as CSSStyleDeclaration) : style(element),
    );
    const at = finger(sheet);
    at('touchstart', 40);
    at('touchmove', 60);
    expect(sheet.style.transform).toBe('translateY(220px)');
    at('touchmove', 30);
    expect(sheet.style.transform).toBe('translateY(190px)');
    at('touchend', 30);
    expect(sheet.style.transform).toBe('');
    expect(sheet.open).toBe(true);
});

it('opens in its place again after it closed under the finger', () => {
    phone();
    show(true, false);
    const sheet = titled('First');
    const at = finger(sheet);
    at('touchstart', 40);
    at('touchmove', 100);
    expect(sheet.classList.contains('is-dragging')).toBe(true);
    // Something else closes it, and the touchend never comes.
    show(false, false);
    show(true, false);
    expect(sheet.open).toBe(true);
    expect(sheet.style.transform).toBe('');
    expect(sheet.classList.contains('is-dragging')).toBe(false);
});

it('breaks a long domain in its description, so it stays in the dialog', () => {
    const domain = `${'bookings'.repeat(7)}.example.com`;
    act(() => root.render(<Dialog open onClose={() => {}} title="Restart?" description={domain} />));
    const said = document.getElementById(document.querySelector('dialog')!.getAttribute('aria-describedby')!)!;
    expect(said.textContent).toBe(domain);
    expect(said.classList).toContain('[overflow-wrap:anywhere]');
});
