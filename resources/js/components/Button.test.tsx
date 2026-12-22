// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { Button } from './Button';

let root: Root;
const press = vi.fn();
const show = (loading: boolean, loadingText?: string) =>
    act(() =>
        root.render(
            <Button loading={loading} loadingText={loadingText} onClick={press}>
                Save
            </Button>,
        ),
    );
const wait = (ms: number) =>
    act(() => {
        vi.advanceTimersByTime(ms);
    });
const button = () => document.querySelector('button')!;
const spins = () => button().querySelector('svg') !== null;

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.useFakeTimers();
    press.mockClear();
    root = createRoot(document.body.appendChild(document.createElement('div')));
    show(false);
    wait(1000);
});

afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

it('is busy at once, but shows no spinner for quick work', () => {
    show(true);
    expect(button().getAttribute('aria-busy')).toBe('true');
    wait(290);
    expect(spins()).toBe(false);
    show(false);
    wait(1000);
    expect(spins()).toBe(false);
    expect(button().hasAttribute('aria-busy')).toBe(false);
});

it('keeps the spinner for half a second and ignores presses until it stops', () => {
    show(true);
    wait(310);
    expect(spins()).toBe(true);
    button().click();
    show(false);
    wait(450);
    expect(spins()).toBe(true);
    button().click();
    expect(press).not.toHaveBeenCalled();
    wait(100);
    expect(spins()).toBe(false);
    button().click();
    expect(press).toHaveBeenCalledOnce();
});

it('keeps its name and its place for focus while it works', () => {
    button().focus();
    show(true);
    wait(310);
    expect(button().textContent).toBe('Save');
    expect(button().disabled).toBe(false);
    expect(document.activeElement).toBe(button());
});
