// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vite-plus/test';

import { enterDialog, leaveDialog } from '@/lib/dialogStack';

import { clearToasts, notify, ToastViewport, updateToast } from './Toast';

const { page, flashListeners } = vi.hoisted(() => ({
    page: { flash: {} as Record<string, string> },
    flashListeners: new Set<(event: { detail: { flash: object } }) => void>(),
}));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    usePage: () => page,
    router: {
        on: (_: string, listener: (event: { detail: { flash: object } }) => void) => {
            flashListeners.add(listener);
            return () => flashListeners.delete(listener);
        },
    },
}));

let root: Root;
const toasts = () => [...document.querySelectorAll<HTMLElement>('[data-toast]')];
const staying = () => toasts().filter((toast) => toast.dataset.leaving === undefined);
const region = (role: string) => document.querySelector(`[role=${role}]`)?.textContent;
const button = (toast: HTMLElement, name: string) =>
    [...toast.querySelectorAll('button')].find((item) => item.textContent?.includes(name))!;
const pass = (ms: number) =>
    act(() => {
        vi.advanceTimersByTime(ms);
    });
const raise = (...args: Parameters<typeof notify>) => {
    let id = 0;
    act(() => {
        id = notify(...args);
    });
    return id;
};
const pointer = (target: Element, type: string, init: PointerEventInit = {}) =>
    act(() => {
        target.dispatchEvent(
            new PointerEvent(type, { bubbles: true, isPrimary: true, pointerId: 1, pointerType: 'touch', ...init }),
        );
    });

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.useFakeTimers();
    page.flash = {};
    const app = document.body.appendChild(document.createElement('div'));
    app.innerHTML = '<button id="save">Save</button><div></div>';
    root = createRoot(app.lastElementChild!);
    act(() => root.render(<ToastViewport />));
});

afterEach(() => {
    act(() => clearToasts());
    act(() => root.unmount());
    document.body.replaceChildren();
    delete document.documentElement.dataset.input;
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

it('has both live regions before the first toast and speaks each kind in its own', () => {
    expect(region('status')).toBe('');
    expect(region('alert')).toBe('');
    raise('success', 'Key saved');
    expect([region('status'), region('alert')]).toEqual(['Key saved', '']);
    raise('error', 'Couldn’t save the key');
    expect(region('alert')).toBe('Couldn’t save the key');
    raise('success', 'Key saved');
    expect(region('status')).toBe('Key saved (2 times)');
    expect(toasts()[0].textContent).toContain('×2');
});

it('stacks older toasts 14px back and 5% smaller, and opens the stack on hover', () => {
    ['one', 'two', 'three', 'four'].forEach((message) => raise('success', message));
    const places = () => toasts().map(({ style }) => [style.getPropertyValue('--y'), style.getPropertyValue('--s')]);
    expect(toasts()).toHaveLength(3);
    expect(places()).toEqual([
        ['-28px', '0.9'],
        ['-14px', '0.95'],
        ['0px', '1'],
    ]);
    expect(toasts().map((toast) => toast.dataset.covered)).toEqual(['', '', undefined]);
    const list = document.querySelector('ol')!;
    pointer(list, 'pointerover', { pointerType: 'mouse' });
    expect(places().every(([, scale]) => scale === '1')).toBe(true);
    expect(toasts().every((toast) => toast.dataset.covered === undefined)).toBe(true);
    pass(60_000);
    expect(staying()).toHaveLength(3);
    pointer(list, 'pointerout', { pointerType: 'mouse' });
    pass(4000);
    expect(staying()).toHaveLength(0);
    pass(140);
    expect(toasts().map((toast) => toast.textContent)).toEqual([expect.stringContaining('four')]);
});

it('waits while the tab is hidden', () => {
    raise('success', 'Saved');
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
    act(() => void document.dispatchEvent(new Event('visibilitychange')));
    pass(60_000);
    expect(staying()).toHaveLength(1);
    hidden.mockReturnValue(false);
    act(() => void document.dispatchEvent(new Event('visibilitychange')));
    pass(4000);
    expect(staying()).toHaveLength(0);
});

it('never takes focus, waits while the keyboard is in it and gives focus back', () => {
    const save = document.querySelector<HTMLElement>('#save')!;
    document.documentElement.dataset.input = 'keyboard';
    save.focus();
    raise('success', 'Saved');
    raise('error', 'Not sent');
    expect(document.activeElement).toBe(save);
    act(() => button(toasts()[1], 'Dismiss').focus());
    pass(60_000);
    expect(staying()).toHaveLength(2);
    act(() => button(toasts()[1], 'Dismiss').click());
    expect(document.activeElement).toBe(button(toasts()[0], 'Dismiss'));
    act(() => button(toasts()[0], 'Dismiss').click());
    expect(document.activeElement).toBe(save);
    pass(140);
    expect(toasts()).toHaveLength(0);
    raise('success', 'Saved again');
    pass(4000);
    expect(staying()).toHaveLength(0);
});

it('does not wait for a button that only a click focused', () => {
    document.documentElement.dataset.input = 'pointer';
    raise('success', 'Saved');
    act(() => button(toasts()[0], 'Dismiss').focus());
    pass(4000);
    expect(staying()).toHaveLength(0);
});

it('runs Undo in the same toast and keeps the keyboard there', () => {
    document.documentElement.dataset.input = 'keyboard';
    const onSelect = vi.fn((id: number) => void updateToast(id, 'loading', 'Turning it on…'));
    const id = raise('success', 'Turned off', { action: { label: 'Undo', onSelect } });
    const [toast] = toasts();
    act(() => button(toast, 'Undo').focus());
    act(() => button(toast, 'Undo').click());
    expect(onSelect).toHaveBeenCalledExactlyOnceWith(id);
    expect(toasts()).toEqual([toast]);
    expect(toast.textContent).toContain('Turning it on…');
    expect(document.activeElement).toBe(button(toast, 'Dismiss'));
});

it('follows a finger sideways and leaves on a flick, but returns after a short, slow pull', () => {
    raise('success', 'Saved');
    const [toast] = toasts();
    Object.defineProperty(toast, 'offsetWidth', { value: 340 });
    toast.setPointerCapture = vi.fn();
    const at = (timeStamp: number, clientX: number, type: string) => {
        const event = new PointerEvent(type, {
            bubbles: true,
            isPrimary: true,
            pointerId: 1,
            pointerType: 'touch',
            clientX,
        });
        Object.defineProperty(event, 'timeStamp', { value: timeStamp });
        act(() => void toast.dispatchEvent(event));
    };
    at(1, 0, 'pointerdown');
    at(400, 40, 'pointermove');
    expect(toast.style.translate).toBe('40px');
    pass(60_000);
    expect(staying()).toHaveLength(1);
    at(1000, 40, 'pointerup');
    expect(toast.style.translate).toBe('');
    expect(staying()).toHaveLength(1);
    at(2000, 0, 'pointerdown');
    at(2050, -40, 'pointermove');
    at(2100, -40, 'pointerup');
    expect(toast.style.translate).toBe('-110%');
    expect(staying()).toHaveLength(0);
});

it('takes a toast that is on its way back from where it is', () => {
    raise('success', 'Saved');
    const [toast] = toasts();
    Object.defineProperty(toast, 'offsetWidth', { value: 340 });
    toast.setPointerCapture = vi.fn();
    // Halfway back: what the browser reports during the transition.
    const style = window.getComputedStyle.bind(window);
    vi.spyOn(window, 'getComputedStyle').mockImplementation((element) =>
        element === toast ? ({ translate: '30px' } as CSSStyleDeclaration) : style(element),
    );
    pointer(toast, 'pointerdown', { clientX: 100 });
    pointer(toast, 'pointermove', { clientX: 110 });
    expect(toast.style.translate).toBe('40px');
});

it('opens the stack on a tap and closes it on a tap elsewhere', () => {
    raise('success', 'one');
    raise('success', 'two');
    pointer(toasts()[1], 'pointerdown');
    pointer(toasts()[1], 'pointerup');
    pointer(toasts()[1], 'click');
    expect(toasts()[0].dataset.covered).toBeUndefined();
    pass(60_000);
    expect(staying()).toHaveLength(2);
    pointer(document.querySelector('#save')!, 'pointerdown');
    expect(toasts()[0].dataset.covered).toBe('');
    pass(4000);
    expect(staying()).toHaveLength(0);
});

it('moves to the top off a control in use, but not off its own buttons', () => {
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 100, 40));
    const edge = () => document.querySelector('ol')?.dataset.edge;
    raise('success', 'one');
    raise('success', 'two');
    const dismiss = button(toasts()[1], 'Dismiss');
    pointer(dismiss, 'pointerdown', { pointerType: 'mouse' });
    act(() => dismiss.focus());
    act(() => dismiss.click());
    pass(140);
    expect(toasts()).toHaveLength(1);
    expect(edge()).toBe('bottom');
    act(() => document.querySelector<HTMLElement>('#save')!.focus());
    raise('success', 'three');
    expect(edge()).toBe('top');
});

it('shows the server’s messages from the first page and from later responses', () => {
    act(() => root.unmount());
    page.flash = { success: 'Welcome back.' };
    root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() => root.render(<ToastViewport />));
    const event = { detail: { flash: page.flash as object } };
    act(() => flashListeners.forEach((listener) => listener(event)));
    expect(toasts()).toHaveLength(1);
    expect(toasts()[0].textContent).not.toContain('×');
    act(() => flashListeners.forEach((listener) => listener({ detail: { flash: { error: 'Not sent.' } } })));
    expect(region('alert')).toBe('Not sent.');
    expect(toasts()).toHaveLength(2);
});

it('shows a message that lasts inside the open dialog, where it can be read and pressed', () => {
    const dialog = document.body.appendChild(document.createElement('dialog'));
    const held = () => dialog.querySelectorAll('[data-toast]').length;
    act(() => enterDialog(dialog));
    raise('success', 'Key saved');
    expect(held()).toBe(0);
    raise('warning', 'Check this change', { lasting: true });
    expect(held()).toBe(2);
    expect(dialog.querySelector('[role=status]')?.textContent).toBe('Check this change');
    act(() => leaveDialog(dialog));
    expect(held()).toBe(0);
    expect(toasts()).toHaveLength(2);
    const shown = toasts().find((toast) => toast.textContent?.includes('Check this change'))!;
    act(() => button(shown, 'Dismiss').click());
    expect(staying().some((toast) => toast.textContent?.includes('Check this change'))).toBe(false);
});

it('leaves the flash messages to a page that shows them itself', () => {
    act(() => root.unmount());
    page.flash = { success: 'Signed out' };
    root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() => root.render(<ToastViewport flash={false} />));
    expect(toasts()).toHaveLength(0);
    raise('warning', 'Check this change', { lasting: true });
    expect(toasts()).toHaveLength(1);
});

describe('a dialog that opens while a message lasts', () => {
    const edge = () => document.querySelector('ol')?.dataset.edge;
    /** A sheet with its button at the bottom, which starts under the screen like the real one. */
    function sheet() {
        const dialog = document.body.appendChild(document.createElement('dialog'));
        dialog.innerHTML = '<button>Create</button>';
        let arrive = () => {};
        const finished = new Promise<void>((resolve) => (arrive = resolve));
        const moving = { playState: 'running', finished };
        const at = { down: 800 };
        dialog.getAnimations = () => (moving.playState === 'running' ? [moving as unknown as Animation] : []);
        vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
            if (this.tagName === 'OL') return new DOMRect(0, edge() === 'top' ? 60 : 800, 390, 90);
            return this.textContent === 'Create' ? new DOMRect(200, 820 + at.down, 160, 32) : new DOMRect();
        });
        return {
            dialog,
            arrive: () =>
                act(async () => {
                    at.down = 0;
                    moving.playState = 'finished';
                    arrive();
                    await finished;
                }),
        };
    }

    it('goes in when the sheet stands still, off its buttons, and back to its place after it', async () => {
        const { dialog, arrive } = sheet();
        raise('warning', 'Check this change', { lasting: true });
        expect(edge()).toBe('bottom');
        act(() => enterDialog(dialog));
        // What moves takes what is in it along.
        expect(dialog.querySelector('[data-toast]')).toBeNull();
        await arrive();
        expect(dialog.querySelector('[data-toast]')).not.toBeNull();
        expect(edge()).toBe('top');
        act(() => leaveDialog(dialog));
        expect(dialog.querySelector('[data-toast]')).toBeNull();
        expect(edge()).toBe('bottom');
    });
});
