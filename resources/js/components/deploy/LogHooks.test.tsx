// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import type { LogLine } from '@/types/models';

import { useLogFilter } from './useLogFilter';
import { useLogScroll, useLogTail } from './useLogScroll';
import { useLogSearch } from './useLogSearch';

const lines: LogLine[] = [
    { n: 7, t: '10:00', msg: 'Retry retry', kind: 'warn' },
    { n: 8, t: '10:01', msg: 'Retry failed', kind: 'err' },
    { n: 9, t: '10:02', msg: 'Ready', kind: 'ok' },
];

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

it('filters the picked line numbers by level and counts waiting lines separately', () => {
    const pick = { id: 'part', label: 'Part', only: new Set([7, 9]), same: false, clear: vi.fn() };
    let filter: ReturnType<typeof useLogFilter>;
    function Filter() {
        filter = useLogFilter(lines, lines.slice(0, 2), pick);
        return null;
    }
    act(() => root.render(<Filter />));
    expect(filter!.indices).toEqual([0]);
    expect(filter!.waiting).toBe(1);
    act(() => filter.setLevel('warn'));
    expect(filter!.indices).toEqual([0]);
    expect(filter!.waiting).toBe(0);
    act(() => filter.setLevel('err'));
    expect(filter!.indices).toEqual([]);
});

it('steps through occurrences on the same line and wraps in both directions', () => {
    let search: ReturnType<typeof useLogSearch>;
    function Search() {
        search = useLogSearch(lines, [0, 1, 2]);
        return null;
    }
    act(() => root.render(<Search />));
    act(() => search.setQuery(' RETRY '));
    expect(search!.current).toEqual({ index: 0, nth: 0 });
    act(() => search.step(1));
    expect(search!.current).toEqual({ index: 0, nth: 1 });
    act(() => search.step(1));
    expect(search!.current).toEqual({ index: 1, nth: 0 });
    act(() => search.step(1));
    expect(search!.current).toEqual({ index: 0, nth: 0 });
    act(() => search.step(-1));
    expect(search!.current).toEqual({ index: 1, nth: 0 });
});

function Live({ entries }: { entries: LogLine[] }) {
    const tail = useLogTail(entries, { live: true, startAtEnd: true, quiet: true });
    const rows = tail.lines.map((_, index) => ({ type: 'line' as const, index }));
    const { scrollerRef, onScroll } = useLogScroll(tail, rows, 22, null, vi.fn());
    return (
        <div role="log" ref={scrollerRef} onScroll={onScroll}>
            {tail.lines.map((line) => line.msg).join(' ')}
        </div>
    );
}

it.each([false, true])('lets new lines in only at the live end (at end = %s)', (atEnd) => {
    act(() => root.render(<Live entries={lines.slice(0, 2)} />));
    const box = document.querySelector<HTMLElement>('[role=log]')!;
    let height = 500;
    let top = atEnd ? 400 : 100;
    Object.defineProperties(box, {
        scrollHeight: { get: () => height },
        clientHeight: { value: 100 },
        scrollTop: {
            get: () => top,
            set: (value: number) => {
                top = Math.min(value, height - box.clientHeight);
            },
        },
    });
    act(() => {
        box.dispatchEvent(new Event('scroll'));
    });
    height = 600;
    act(() => root.render(<Live entries={lines} />));
    expect(box.textContent).toBe(atEnd ? 'Retry retry Retry failed Ready' : 'Retry retry Retry failed');
    expect(box.scrollTop).toBe(atEnd ? 500 : 100);
});
