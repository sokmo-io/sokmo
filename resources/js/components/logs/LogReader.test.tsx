// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { LogReader } from '@/components/logs/LogReader';
import type { LogMark } from '@/lib/logDigest';
import type { LogLine } from '@/types/models';

vi.mock('@inertiajs/react', () => ({ Link: 'a', http: {}, router: {} }));

const start = new Date(2026, 11, 24, 13, 0, 0).getTime();
const words = ['order', 'cart', 'invoice', 'refund', 'parcel'];
const line = (n: number, msg = `${words[n % 5]} saved`, kind: LogLine['kind'] = 'info'): LogLine => ({
    t: new Date(start + n * 60_000).toISOString(),
    msg,
    kind,
    n,
});
/** One line a minute for an hour, with `odd` in the place of some. */
const hour = (odd: Record<number, [msg: string, kind: LogLine['kind']]> = {}) =>
    Array.from({ length: 60 }, (_, n) => line(n, ...(odd[n] ?? [])));
const failed = (from: number, to: number) =>
    Object.fromEntries(
        Array.from({ length: to - from + 1 }, (_, i): [number, [string, 'err']] => [
            from + i,
            [`ERROR order ${i + 1} failed`, 'err'],
        ]),
    );

let root: Root;
const text = () => document.body.textContent ?? '';
const strip = () => document.querySelector<HTMLElement>('[role=slider]');
const chip = () => document.querySelector<HTMLButtonElement>('[aria-label^="Show all lines again"]');
const rows = () => Array.from(document.querySelectorAll<HTMLButtonElement>('ul button[aria-pressed]'));
const numbers = () =>
    Array.from(document.querySelectorAll('[data-line]'), (row) => Number(row.getAttribute('data-line')));
const button = (words: string) =>
    Array.from(document.querySelectorAll('button')).find((one) => one.textContent?.includes(words))!;
const click = (target: HTMLElement) => act(async () => target.click());
const show = (lines: LogLine[], marks?: LogMark[]) =>
    act(async () => root.render(<LogReader lines={lines} label="Web log" fileName="web.log" marks={marks} />));
const key = (key: string, extra: KeyboardEventInit = {}) =>
    act(async () => strip()!.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, ...extra })));
/** `at` in bars of one minute, each 10 px wide. */
const point = (type: string, at: number) =>
    act(async () => {
        strip()!.dispatchEvent(
            new PointerEvent(type, {
                clientX: at * 10 + 5,
                button: 0,
                pointerId: 1,
                pointerType: 'mouse',
                bubbles: true,
            }),
        );
    });

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(600);
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({
        x: 0,
        y: 0,
        top: 0,
        left: 0,
        bottom: 76,
        height: 76,
        right: 597,
        width: 597,
        toJSON: () => ({}),
    });
    HTMLElement.prototype.setPointerCapture = () => {};
    history.replaceState(null, '', '/sites/shop/logs');
    document.body.innerHTML = '<div id="app"></div>';
    root = createRoot(document.getElementById('app')!);
});

afterEach(async () => {
    await act(async () => root.unmount());
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

it('is only the lines while a log is short or has nothing to say', async () => {
    await show([line(1), line(2, 'ERROR no', 'err'), line(3)]);
    expect(strip()).toBeNull();
    expect(text()).not.toContain('counted once');
    expect(numbers()).toEqual([1, 2, 3]);

    await show(hour());
    expect(strip()).not.toBeNull();
    expect(text()).toContain('No errors or warnings');
    expect(text()).not.toContain('counted once');
});

it('shows the lines of a bar that somebody presses, until they press it again', async () => {
    await show(hour({ 20: ['ERROR no route', 'err'] }));
    await point('pointerdown', 20);
    await point('pointerup', 20);
    expect(numbers()).toEqual([20]);
    expect(chip()).not.toBeNull();
    expect(strip()!.querySelector('[data-picked]')).not.toBeNull();
    await point('pointerdown', 20);
    await point('pointerup', 20);
    expect(chip()).toBeNull();
    expect(numbers()).toHaveLength(60);
});

it('lets the lines wait until a drag is over, and then moves one edge', async () => {
    await show(hour());
    await point('pointerdown', 10);
    await point('pointermove', 14);
    expect(chip()).toBeNull();
    await point('pointerup', 14);
    expect(numbers()).toEqual([10, 11, 12, 13, 14]);
    // The right edge is at the start of minute 15.
    await point('pointerdown', 14.6);
    await point('pointermove', 17);
    await point('pointerup', 17);
    expect(numbers()).toEqual([10, 11, 12, 13, 14, 15, 16, 17]);
    // A press that does not move picks its bar, also beside an edge.
    await point('pointerdown', 18);
    await point('pointerup', 18);
    expect(numbers()).toEqual([18]);
    await click(chip()!);
    expect(numbers()).toHaveLength(60);
});

it('works with the keyboard and reads out what it is on', async () => {
    await show(hour({ 58: ['WARN slow', 'warn'] }), [{ at: start + 58 * 60_000, sha: 'b7e21d0' }]);
    await key('ArrowLeft');
    expect(strip()!.getAttribute('aria-valuetext')).toContain('1 warning, b7e21d0 went live');
    await key('Enter');
    expect(numbers()).toEqual([58]);
    await key('ArrowLeft', { shiftKey: true });
    await key('ArrowLeft', { shiftKey: true });
    expect(numbers()).toEqual([56, 57, 58]);
    await key('Escape');
    expect(chip()).toBeNull();
});

it('counts a message once and shows all of its lines', async () => {
    await show(
        hour({
            5: ['ERROR order 7 failed', 'err'],
            6: ['#0 /srv/app/Order.php(12): pay()', 'info'],
            9: ['WARN slow', 'warn'],
            40: ['ERROR order 8 failed', 'err'],
        }),
    );
    expect(rows()).toHaveLength(2);
    expect(rows()[0].textContent).toContain('order 7 to 8 failed');
    expect(rows()[0].querySelector('mark')!.textContent).toBe('7 to 8');
    await click(rows()[0]);
    expect(rows()[0].getAttribute('aria-pressed')).toBe('true');
    expect(numbers()).toEqual([5, 6, 40]);
    // One pick at a time.
    await point('pointerdown', 9);
    await point('pointerup', 9);
    expect(rows()[0].getAttribute('aria-pressed')).toBe('false');
    expect(numbers()).toEqual([9]);
});

it('shows five kinds, then more, then five again', async () => {
    const kinds = ['a', 'b', 'c', 'd', 'e', 'f', 'g'].map((name, i) => [i * 3, [`ERROR ${name} is gone`, 'err']]);
    await show(hour(Object.fromEntries(kinds)));
    expect(rows()).toHaveLength(5);
    await click(button('2 more'));
    expect(rows()).toHaveLength(7);
    await click(button('Show fewer'));
    expect(rows()).toHaveLength(5);
});

it('says when one error is new and came often, and goes to the first one', async () => {
    await show(hour(failed(10, 12)));
    expect(text()).not.toContain('One error came');
    await show(hour(failed(50, 59)), [{ at: start + 48 * 60_000, sha: 'b7e21d0' }]);
    expect(text()).toContain('One error came 10 times since');
    expect(text()).toContain('A deploy went live about 2 minutes earlier. Counted in the last 60 lines, from');
    await click(rows()[0]);
    await click(button('Show the first one'));
    expect(chip()).toBeNull();
    expect(location.hash).toBe('#L50');
});

it('leaves no timer behind when the log closes just after a jump to a line', async () => {
    const later = vi.spyOn(window, 'setTimeout');
    const stopped = vi.spyOn(window, 'clearTimeout');
    history.replaceState(null, '', '/sites/shop/logs#L50');
    await show(hour());
    const jumps = later.mock.calls.flatMap(([, wait], at) => (wait === 250 ? [later.mock.results[at].value] : []));
    expect(jumps).not.toHaveLength(0);

    await act(async () => root.unmount());
    const cleared = stopped.mock.calls.map(([timer]) => timer);
    expect(jumps.filter((timer) => !cleared.includes(timer))).toEqual([]);
    root = createRoot(document.getElementById('app')!);
});

it('keeps the pick while lines come, and the two counts agree', async () => {
    const lines = hour(failed(50, 59));
    await show(lines);
    await click(rows()[0]);
    document.querySelector<HTMLElement>('[data-line="50"]')!.closest('[tabindex="0"]')!.scrollTop = 300;
    await show([...lines, line(60), line(61, 'ERROR order 99 failed', 'err')]);
    expect(numbers()).toHaveLength(11);
    expect(numbers().at(-1)).toBe(61);
    // The label of the pick follows them, and the log does not jump back to its first line.
    expect(chip()!.textContent).toBe('order 1 to 99 failed');
    expect(document.querySelector<HTMLElement>('[data-line="50"]')!.closest('[tabindex="0"]')!.scrollTop).toBe(300);
    expect(button('Errors').textContent).toContain('11');
    expect(rows()[0].textContent).toContain('11');
});

it('does without times', async () => {
    await show(hour(failed(50, 59)).map((line) => ({ ...line, t: '' })));
    expect(strip()).toBeNull();
    expect(text()).not.toContain('One error came');
    expect(rows()[0].textContent).toContain('first line 50');
    expect(rows()[0].textContent).toContain('last line 59');
});

it('writes what a log says as text only', async () => {
    const bad = '<img src=x onerror=alert(1)>';
    await show(hour({ 3: [`ERROR ${bad} "<b>a</b>"`, 'err'], 4: [`ERROR ${bad} "<b>c</b>"`, 'err'] }));
    expect(rows()[0].textContent).toContain(bad);
    expect(document.querySelector('img, b')).toBeNull();
});
