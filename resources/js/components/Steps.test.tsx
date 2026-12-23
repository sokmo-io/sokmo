// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { StepChecklist, type ChecklistItem, type StepState } from './Steps';

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.useFakeTimers({ now: new Date('2026-12-23T10:01:05Z') });
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    // The shared clock stops its timer a moment after its last reader left.
    vi.runOnlyPendingTimers();
    document.body.replaceChildren();
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

const show = (item: Partial<ChecklistItem>) =>
    act(() =>
        root.render(<StepChecklist items={[{ key: 5, label: 'Install PostgreSQL', state: 'running', ...item }]} />),
    );
const lines = (count: number) => Array.from({ length: count }, (_, i) => `line ${i + 1}\n`).join('');
const details = () => document.querySelector('details') as HTMLDetailsElement;
const box = () => document.querySelector('pre') as HTMLPreElement;
const pill = () => document.querySelector<HTMLButtonElement>('details button');

/** The box is 100 px high and every line 20 px. */
function measured(count: number) {
    Object.defineProperty(box(), 'scrollHeight', { configurable: true, value: count * 20 });
    Object.defineProperty(box(), 'clientHeight', { configurable: true, value: 100 });
}
function scrollTo(top: number) {
    act(() => {
        box().scrollTop = top;
        box().dispatchEvent(new Event('scroll'));
    });
}

it('opens the running step, follows its newest line and folds it away when it is done', () => {
    show({ output: lines(10) });
    expect(details().open).toBe(true);
    measured(20);
    show({ output: lines(20) });
    expect(box().scrollTop).toBe(400);
    show({ output: lines(20), state: 'ok', duration_ms: 4000 });
    expect(details().open).toBe(false);
});

it('stays where someone reads, says what came after, and goes back to the end', () => {
    show({ output: lines(20) });
    measured(20);
    scrollTo(40);
    expect(pill()).toBeNull();
    measured(23);
    show({ output: lines(23) });
    expect(box().scrollTop).toBe(40);
    expect(pill()?.textContent).toContain('new lines');
    act(() => pill()?.click());
    expect(box().scrollTop).toBe(460);
    expect(pill()).toBeNull();

    scrollTo(40);
    show({ output: lines(23), state: 'ok', duration_ms: 4000 });
    expect(details().open).toBe(true);
});

it('leaves a failed step open, and one that was closed by hand closed', () => {
    show({ output: lines(3) });
    act(() => {
        details().open = false;
        details().dispatchEvent(new Event('toggle'));
    });
    show({ output: lines(4) });
    expect(details().open).toBe(false);
    show({ output: lines(4), state: 'failed', duration_ms: 4000 });
    expect(details().open).toBe(true);
});

it('counts the time of the running step, without telling a screen reader every second', () => {
    show({ started_at: '2026-12-23T10:00:00Z' });
    const time = () => document.querySelector('time') as HTMLTimeElement;
    expect(time().textContent).toBe('1:05');
    act(() => {
        vi.advanceTimersByTime(2000);
    });
    expect(time().textContent).toBe('1:07');
    expect(time().closest('[aria-live]')?.getAttribute('aria-live')).toBe('off');
});

it('colours the output, and copies as what the server printed', () => {
    show({ output: '[info] Installing\nSetting up curl (8.5.0) ...\n' });
    expect(box().textContent).toBe('[info] Installing\nSetting up curl (8.5.0) ...');
    expect(box().querySelector('.text-info-fg')?.textContent).toBe('[info]');
});

it('folds checks that passed once the setup has begun, and opens them again', () => {
    const names = ['Ubuntu', 'systemd', 'Disk space', 'Memory'];
    const list = (step: StepState, check: StepState = 'ok') =>
        act(() =>
            root.render(
                <StepChecklist
                    waterfall
                    items={[
                        ...names.map((label): ChecklistItem => ({ key: label, label, check: true, state: check })),
                        { key: 1, label: 'Connect', state: step },
                    ]}
                />,
            ),
        );
    const text = () => document.body.textContent;
    list('pending');
    expect(text()).toContain('Disk space');
    list('running');
    expect(text()).not.toContain('Disk space');
    expect(text()).toContain('4 checks passed before the setup');
    act(() => document.querySelector<HTMLButtonElement>('button[aria-expanded=false]')?.click());
    expect(text()).toContain('Disk space');
    list('failed', 'failed');
    expect(text()).toContain('Disk space');
    expect(document.querySelector('button')).toBeNull();
});

it('gives the running step its place on the clock', () => {
    act(() =>
        root.render(
            <StepChecklist
                waterfall
                items={[
                    { key: 1, label: 'Connect', state: 'ok', duration_ms: 15000 },
                    { key: 2, label: 'Packages', state: 'running', started_at: '2026-12-23T10:00:20Z' },
                ]}
            />,
        ),
    );
    const widths = () => [...document.querySelectorAll<HTMLElement>('span[style]')].map((bar) => bar.style.width);
    expect(widths()).toEqual(['25%', '75%']);
    act(() => {
        vi.advanceTimersByTime(15000);
    });
    expect(widths()).toEqual(['20%', '80%']);
});
