// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { announce } from '@/lib/announce';
import type { LogLine } from '@/types/models';

import { goToLines, LogViewer, type LogPick, type LogViewerProps } from './LogViewer';

vi.mock('@/lib/announce', () => ({ announce: vi.fn() }));

const words = ['order', 'cart', 'invoice', 'refund', 'parcel'];
const line = (n: number, msg = `${words[n % 5]} saved`, kind: LogLine['kind'] = 'info'): LogLine => ({
    n,
    t: '2026-12-21T10:00:00Z',
    msg,
    kind,
});
const log = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, i) => line(from + i));

/** happy-dom has no layout: every row is 20 px high in a box of 200 px. */
const ROW = 20;
const VIEW = 200;
const box = () => document.querySelector<HTMLElement>('[role=region]')!;
const rows = () => Array.from(document.querySelectorAll<HTMLElement>('[data-line]'));
const contentHeight = () => {
    const drawn = document.querySelector<HTMLElement>('[role=log]')?.style.height;
    return drawn ? parseFloat(drawn) : rows().length * ROW;
};
let grew: (() => void)[] = [];

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.useFakeTimers();
    let top = 0;
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
        const at = rows().indexOf(this);
        return at < 0 ? new DOMRect(0, 0, 600, VIEW) : new DOMRect(0, at * ROW - top, 600, ROW);
    });
    grew = [];
    vi.stubGlobal(
        'ResizeObserver',
        class {
            constructor(private readonly changed: () => void) {}
            observe() {
                grew.push(this.changed);
            }
            disconnect() {
                grew = grew.filter((one) => one !== this.changed);
            }
        },
    );
    history.replaceState(null, '', '/deploys/1');
    const host = document.body.appendChild(document.createElement('div'));
    // The box is new with every test, so its sizes go on it as soon as React makes it.
    const make = document.createElement.bind(document);
    vi.spyOn(document, 'createElement').mockImplementation(((name: string) => {
        const element = make(name);
        if (name !== 'div') return element;
        const sized = () => element.getAttribute('role') === 'region';
        return Object.defineProperties(element, {
            clientHeight: { get: () => (sized() ? VIEW : 0) },
            scrollHeight: { get: () => (sized() ? Math.max(VIEW, contentHeight()) : 0) },
            scrollTop: {
                get: () => (sized() ? top : 0),
                set: (to: number) => {
                    if (sized()) top = Math.max(0, Math.min(to, contentHeight() - VIEW));
                },
            },
        });
    }) as typeof document.createElement);
    root = createRoot(host);
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.mocked(announce).mockClear();
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

const show = (props: Partial<LogViewerProps>) =>
    act(() => root.render(<LogViewer lines={log(1, 50)} fileName="shop.log" {...props} />));
const numbers = () => rows().map((row) => Number(row.dataset.line));
const button = (words: string) =>
    Array.from(document.querySelectorAll('button')).find((one) => one.textContent?.includes(words));
const press = (words: string) => act(() => button(words)!.click());
const scrollTo = (to: number) =>
    act(() => {
        box().scrollTop = to;
        box().dispatchEvent(new Event('scroll'));
    });
const count = () => document.querySelector('#log-search-count')?.textContent;
const input = () => document.querySelector<HTMLInputElement>('input[type=search]')!;
const find = (words: string) =>
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input(), words);
        input().dispatchEvent(new Event('input', { bubbles: true }));
    });
const enter = (shiftKey = false) =>
    act(() => {
        input().dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', shiftKey, bubbles: true }));
    });
/** The number of the first row on the screen, and how far it is from the top. */
const reading = () => [numbers()[Math.ceil(box().scrollTop / ROW)], box().scrollTop % ROW];
const part = (extra: Partial<LogPick> = {}): LogPick => ({
    id: 'part',
    label: 'Part',
    only: new Set([1, 2, 3]),
    same: false,
    clear: vi.fn(),
    ...extra,
});

it('opens a live log at its end, but at the line that the address names', () => {
    show({ live: true });
    expect(box().scrollTop).toBe(800);
    act(() => root.render(null));
    history.replaceState(null, '', '#L20');
    show({ live: true });
    expect(box().scrollTop).toBe(19 * ROW - 8);
    expect(document.querySelector('#L20')!.className).toContain('bg-info-muted');
    act(() => root.render(null));
    history.replaceState(null, '', '/deploys/1');
    show({ startAtEnd: true });
    expect(box().scrollTop).toBe(800);
});

it('holds new lines while somebody reads further up, and lets them in on request', () => {
    const onHold = vi.fn();
    show({ live: true, onHold });
    scrollTo(300);
    expect(onHold).toHaveBeenLastCalledWith(true);
    show({ live: true, onHold, lines: log(1, 60) });
    expect(numbers().at(-1)).toBe(50);
    expect(box().scrollTop).toBe(300);
    press('new lines');
    expect(onHold).toHaveBeenLastCalledWith(false);
    expect(numbers().at(-1)).toBe(60);
    expect(box().scrollTop).toBe(1000);
    expect(document.activeElement).toBe(box());
    expect(button('new line')).toBeUndefined();
});

it('goes to a line that waits, or comes from outside', () => {
    show({ live: true });
    scrollTo(300);
    show({ live: true, lines: log(1, 90) });
    act(() => goToLines({ from: 60, to: 60 }));
    expect(numbers().at(-1)).toBe(90);
    expect(box().scrollTop).toBe(59 * ROW - 8);
    history.replaceState(null, '', '#L10');
    act(() => {
        window.dispatchEvent(new Event('hashchange'));
    });
    expect(box().scrollTop).toBe(9 * ROW - 8);
});

it('keeps the line that somebody reads in its place when older lines come in front', () => {
    show({ lines: log(21, 70) });
    scrollTo(300);
    expect(reading()).toEqual([36, 0]);
    show({ lines: log(1, 70) });
    expect(reading()).toEqual([36, 0]);
});

it('stays at the end when the last rows turn out higher', () => {
    show({ live: true });
    box().scrollTop = 700;
    act(() => grew.forEach((changed) => changed()));
    expect(box().scrollTop).toBe(800);
    scrollTo(300);
    act(() => grew.forEach((changed) => changed()));
    expect(box().scrollTop).toBe(300);
});

it('gives up a filter or a part that hides the line of a link', () => {
    const pick = part();
    show({ lines: [...log(1, 10), line(11, 'no route', 'err')] });
    press('Errors');
    expect(numbers()).toEqual([11]);
    act(() => goToLines({ from: 4, to: 5 }));
    expect(numbers()).toHaveLength(11);
    show({ pick });
    act(() => goToLines({ from: 2, to: 2 }));
    expect(pick.clear).not.toHaveBeenCalled();
    act(() => goToLines({ from: 9, to: 9 }));
    expect(pick.clear).toHaveBeenCalledOnce();
});

it('starts a part at its first line, and shows every level of one message', () => {
    const lines = [...log(1, 40), line(41, 'slow', 'warn')];
    show({ lines });
    scrollTo(300);
    press('Warnings');
    show({ lines, pick: part({ same: true, only: new Set(numbers().concat(1, 2, 3)) }) });
    expect(numbers()).toEqual([1, 2, 3, 41]);
    show({ lines });
    expect(box().scrollTop).toBe(41 * ROW - VIEW);
    show({ lines, pick: part({ only: new Set(log(1, 30).map(({ n }) => n!)) }) });
    expect(box().scrollTop).toBe(0);
});

it('opens repeated lines for a link and for the match, and folds them again after it', () => {
    show({ lines: [line(1), line(2, 'retry'), line(3, 'retry'), line(4, 'retry'), line(5)] });
    expect(numbers()).toEqual([1, 2, 5]);
    find('retry');
    expect(numbers()).toEqual([1, 2, 3, 4, 5]);
    find('');
    expect(numbers()).toEqual([1, 2, 5]);
    act(() => goToLines({ from: 3, to: 3 }));
    expect(numbers()).toEqual([1, 2, 3, 4, 5]);
});

it('starts again at the first match for other words and another level, and goes back with Shift', () => {
    show({ lines: [...log(1, 10), line(11, 'cart lost', 'err'), line(12, 'cart gone', 'err')] });
    find('saved');
    enter();
    enter();
    expect(count()).toBe('3 of 10');
    enter(true);
    expect(count()).toBe('2 of 10');
    find('cart');
    expect(count()).toBe('1 of 4');
    enter();
    press('Errors');
    expect(count()).toBe('1 of 2');
});

it('leaves a slash to the field somebody types in', () => {
    show({});
    const other = document.body.appendChild(document.createElement('input'));
    other.focus();
    const slash = new KeyboardEvent('keydown', { key: '/', bubbles: true, cancelable: true });
    act(() => {
        other.dispatchEvent(slash);
    });
    expect(slash.defaultPrevented).toBe(false);
    expect(document.activeElement).toBe(other);
});

it('believes the page about the error and the counts', () => {
    const lines = [...log(1, 5), line(6, 'at pay()', 'err'), line(7, 'no route', 'err')];
    show({ lines });
    expect(button('First error')!.textContent).toContain('line 6');
    expect(button('Errors')!.textContent).toBe('Errors2');
    show({ lines, errorLine: 7, counts: { all: 7, warn: 0, err: 1 } });
    expect(button('The error')!.textContent).toContain('line 7');
    expect(button('Errors')!.textContent).toBe('Errors1');
});

it('draws the rows of the place that somebody scrolls to in a very long log', () => {
    show({ lines: log(1, 3000) });
    expect(numbers()[0]).toBe(1);
    expect(numbers().length).toBeLessThan(200);
    // A long log draws its rows at 22 px.
    scrollTo(1000 * 22);
    expect(numbers()).toContain(1001);
    expect(numbers()).not.toContain(1);
});

it('speaks new lines together, unless the page speaks itself', () => {
    show({ live: true, quiet: true });
    show({ live: true, quiet: true, lines: log(1, 51) });
    act(() => {
        vi.advanceTimersByTime(20_000);
    });
    expect(announce).not.toHaveBeenCalled();
    show({ live: true, lines: log(1, 52) });
    show({ live: true, lines: [...log(1, 53), line(54, 'no route', 'err')] });
    act(() => {
        vi.advanceTimersByTime(20_000);
    });
    expect(announce).toHaveBeenCalledExactlyOnceWith('3 new log lines, 1 error.');
});
