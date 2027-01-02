// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, hydrateRoot, type Root } from 'react-dom/client';
import { renderToString } from 'react-dom/server';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { useNow } from '@/hooks/useNow';

import { LastCheck } from './ServerRack';
import { Time } from './Time';

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);

const start = new Date('2026-12-22T12:00:00Z');
let hidden = false;
let box: HTMLElement;
let root: Root;

function setHidden(value: boolean) {
    hidden = value;
    act(() => void document.dispatchEvent(new Event('visibilitychange')));
}

beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(start);
    vi.spyOn(document, 'hidden', 'get').mockImplementation(() => hidden);
    box = document.body.appendChild(document.createElement('div'));
    root = createRoot(box);
});

afterEach(() => {
    act(() => root.unmount());
    act(() => void vi.runOnlyPendingTimers());
    box.remove();
    hidden = false;
    vi.useRealTimers();
    vi.restoreAllMocks();
});

function Ticker({ every }: { every: number }) {
    return <i>{useNow(every) - start.getTime()}</i>;
}

it('ages with one timer, stops on a hidden tab and catches up when shown', () => {
    act(() =>
        root.render(
            <>
                <Time at="2026-12-22T11:57:00Z" prefix="checked " />
                <Time at="2026-12-22T11:50:00Z" mode="short" />
                <Ticker every={1000} />
            </>,
        ),
    );
    const [checked, short] = box.querySelectorAll('time');
    expect(checked.dateTime).toBe('2026-12-22T11:57:00Z');
    expect(checked.title).toMatch(/^Tue 22 Dec 2026, /);
    expect(checked.textContent).toContain('checked 3\u00a0min ago');
    expect(vi.getTimerCount()).toBe(1);

    act(() => void vi.advanceTimersByTime(60_000));
    expect(box.querySelector('i')?.textContent).toBe('60000');
    expect(checked.textContent).toContain('4\u00a0min ago');
    expect(short.textContent).toContain('11\u00a0min');

    setHidden(true);
    expect(vi.getTimerCount()).toBe(0);
    act(() => void vi.advanceTimersByTime(3_600_000));
    expect(checked.textContent).toContain('4\u00a0min ago');

    setHidden(false);
    expect(checked.textContent).toContain('1\u00a0hr ago');
    expect(vi.getTimerCount()).toBe(1);
});

it('reads inside a sentence and has a fallback', () => {
    act(() => root.render(<Time at="2026-12-21T12:00:00Z" mode="date" prefix="Unreachable since " />));
    expect(box.textContent).toMatch(/^Unreachable since yesterday \d\d:\d\d, Mon 21 Dec 2026/);
    act(() => root.render(<Time at={null} fallback="never" />));
    expect(box.textContent).toBe('never');
});

it('hydrates a page the server rendered a minute earlier without a mismatch', () => {
    const page = <Time at="2026-12-22T11:57:00Z" />;
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    act(() => root.unmount());
    box.innerHTML = renderToString(page);
    vi.setSystemTime(start.getTime() + 60_000);
    act(() => {
        root = hydrateRoot(box, page);
    });
    expect(error).not.toHaveBeenCalled();
});

it('says the age of a last check as every other age', () => {
    const said = (at: string) => {
        act(() => root.render(<LastCheck at={at} />));
        return box.textContent;
    };
    expect(said('2026-12-22T09:00:00Z')).toBe('last check 3\u00a0hr ago');
    expect(said('2026-12-22T11:59:50Z')).toBe('last check just now');
});
