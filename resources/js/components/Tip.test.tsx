// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { Tip } from './Tip';
import { Tooltip } from './Tooltip';
import { Pulse } from './Pulse';

let root: Root;
const tip = () => document.querySelector<HTMLElement>('[role=tooltip]');
const pointer = (target: HTMLElement, type: string, pointerType = 'mouse') => {
    act(() => {
        target.dispatchEvent(new PointerEvent(type, { bubbles: true, pointerType }));
    });
};

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.useFakeTimers();
    const media = window.matchMedia('(min-width: 0px)');
    vi.spyOn(media, 'matches', 'get').mockReturnValue(true);
    vi.spyOn(window, 'matchMedia').mockReturnValue(media);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});

afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

it('waits for a sustained hover, then shares warmth with other triggers and chart tips', () => {
    act(() =>
        root.render(
            <>
                <Tip text="First">
                    <button>A</button>
                </Tip>
                <Tip text="Next">
                    <button>B</button>
                </Tip>
            </>,
        ),
    );
    const [first, next] = document.querySelectorAll('button');
    pointer(first, 'pointerover');
    pointer(first, 'pointerout');
    pointer(next, 'pointerover');
    act(() => {
        vi.advanceTimersByTime(499);
    });
    expect(tip()).toBeNull();
    act(() => {
        vi.advanceTimersByTime(1);
    });
    expect(tip()?.textContent).toBe('Next');
    expect(tip()?.hasAttribute('data-instant')).toBe(false);
    pointer(next, 'pointerout');
    expect(tip()).toBeNull();
    pointer(first, 'pointerover');
    expect(tip()?.textContent).toBe('First');
    expect(tip()?.hasAttribute('data-instant')).toBe(true);
    act(() => {
        window.dispatchEvent(new Event('scroll'));
    });
    expect(tip()).toBeNull();
    act(() => root.render(<Tooltip>Chart</Tooltip>));
    expect(document.querySelector('.ui-tip-in[data-instant][aria-hidden=true]')?.textContent).toBe('Chart');
});

it('describes the focused trigger immediately and dismisses on Escape without moving focus', () => {
    const onFocus = vi.fn();
    act(() =>
        root.render(
            <Tip text="Helpful">
                <button aria-describedby="hint" onFocus={onFocus}>
                    Action
                </button>
            </Tip>,
        ),
    );
    const button = document.querySelector('button')!;
    act(() => button.focus());
    expect(onFocus).toHaveBeenCalledOnce();
    expect(tip()?.textContent).toBe('Helpful');
    expect(tip()?.hasAttribute('data-instant')).toBe(true);
    expect(tip()?.id).toBeTruthy();
    expect(button.getAttribute('aria-describedby')).toBe(`hint ${tip()?.id}`);
    act(() => {
        button.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, key: 'Escape' }));
    });
    expect(tip()).toBeNull();
    expect(button.getAttribute('aria-describedby')).toBe('hint');
    expect(document.activeElement).toBe(button);
});

it('ignores touches even on a hybrid device, and mouse events on a touch-only device', () => {
    act(() =>
        root.render(
            <Tip text="Hidden">
                <button>Action</button>
            </Tip>,
        ),
    );
    const button = document.querySelector('button')!;
    pointer(button, 'pointerover', 'touch');
    act(() => {
        vi.advanceTimersByTime(600);
    });
    expect(tip()).toBeNull();
    vi.spyOn(window.matchMedia(''), 'matches', 'get').mockReturnValue(false);
    pointer(button, 'pointerover');
    act(() => {
        vi.advanceTimersByTime(600);
    });
    expect(tip()).toBeNull();
});

it('allows focus on a disabled control’s wrapper and flips below near the viewport edge', () => {
    act(() =>
        root.render(
            <Tip text="Minimum">
                <button disabled>Fewer</button>
            </Tip>,
        ),
    );
    const wrapper = document.querySelector('button')!.parentElement!;
    expect(wrapper.tabIndex).toBe(0);
    vi.spyOn(wrapper, 'getBoundingClientRect').mockReturnValue(new DOMRect(-10, 2, 12, 18));
    vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockReturnValue(60);
    act(() => wrapper.focus());
    expect(tip()?.textContent).toBe('Minimum');
    expect(tip()?.style.top).toBe('28px');
    expect(tip()?.style.left).toBe('8px');
    expect(tip()?.style.transformOrigin).toBe('0px 0px');
    act(() => wrapper.blur());
    expect(tip()).toBeNull();
});

it('explains both pulse percentiles on focus and in the touch caption', () => {
    act(() => root.render(<Pulse checks={[{ status_code: 200, response_ms: 42 }]} />));
    const labels = document.querySelectorAll<HTMLElement>('figcaption [tabindex="0"]');
    const caption = document.querySelector('.touch-only')?.textContent;
    for (const [index, text] of [
        'Median: half of checks answered faster than this',
        '95% of checks answered faster than this',
    ].entries()) {
        act(() => labels[index].focus());
        expect(tip()?.textContent).toBe(text);
        expect(caption).toContain(text);
    }
});
