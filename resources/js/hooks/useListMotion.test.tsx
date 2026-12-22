// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vite-plus/test';

import { planMotion, useListMotion, type Boxes } from './useListMotion';

const boxes = (ids: string[], height = 20): Boxes =>
    new Map(ids.map((id, i) => [id, { left: 0, top: i * height, width: 100, height }]));

describe('planMotion', () => {
    it('moves the rows below a new one and lets it in', () => {
        const plan = planMotion(boxes(['a', 'b']), boxes(['new', 'a', 'b']));
        expect(plan.moved).toEqual([
            { id: 'a', dx: 0, dy: -20 },
            { id: 'b', dx: 0, dy: -20 },
        ]);
        expect(plan.entered).toEqual([{ id: 'new', delay: 0 }]);
        expect(plan.wait).toBe(0);
    });
    it('closes a gap after the removed row has faded', () => {
        const plan = planMotion(boxes(['a', 'b', 'c']), boxes(['a', 'c']));
        expect(plan.left).toEqual(['b']);
        expect(plan.moved).toEqual([{ id: 'c', dx: 0, dy: 20 }]);
        expect(plan.wait).toBe(180);
    });
    it('does not wait for a row that falls off the end', () => {
        expect(planMotion(boxes(['a', 'b']), boxes(['new', 'a'])).wait).toBe(0);
    });
    it('staggers new rows by 30 ms, never more than 240 ms', () => {
        const ids = Array.from({ length: 12 }, (_, i) => `n${i}`);
        const delays = planMotion(boxes(['a']), boxes([...ids, 'a'])).entered.map(({ delay }) => delay);
        expect(delays.slice(0, 3)).toEqual([0, 30, 60]);
        expect(Math.max(...delays)).toBe(240);
    });
});

describe('useListMotion', () => {
    let box: HTMLElement;
    let root: Root;
    let played: Array<{ id: string; options: KeyframeAnimationOptions }>;

    function List({ ids, view }: { ids: string[]; view?: string }) {
        const list = useListMotion<HTMLUListElement>(ids, view);
        return (
            <ul ref={list}>
                {ids.map((id) => (
                    <li key={id} data-item={id}>
                        {id}
                    </li>
                ))}
            </ul>
        );
    }
    const show = (ids: string[], view?: string) => {
        played = [];
        act(() => root.render(<List ids={ids} view={view} />));
    };

    beforeEach(() => {
        vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
        vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
            const at = this.parentElement?.tagName === 'UL' ? [...this.parentElement.children].indexOf(this) : 0;
            return new DOMRect(0, at * 20, 100, 20);
        });
        Element.prototype.animate = function (this: HTMLElement, _: unknown, options: KeyframeAnimationOptions) {
            played.push({ id: this.dataset.item ?? 'ghost', options });
            return { cancel: vi.fn() } as unknown as Animation;
        } as typeof Element.prototype.animate;
        box = document.body.appendChild(document.createElement('div'));
        root = createRoot(box);
    });
    afterEach(() => {
        act(() => root.unmount());
        box.remove();
        document.documentElement.removeAttribute('data-input');
        vi.restoreAllMocks();
        vi.unstubAllGlobals();
    });

    it('stays still on the first load, on a new order of another view and when nothing changed', () => {
        show(['a', 'b']);
        expect(played).toEqual([]);
        show(['b', 'a'], 'sorted');
        expect(played).toEqual([]);
        show(['b', 'a'], 'sorted');
        expect(played).toEqual([]);
    });
    it('moves, lets in and fades out with the agreed times', () => {
        show(['a', 'b']);
        show(['new', 'a']);
        expect(played.map(({ id, options }) => [id, options.duration, options.delay ?? 0])).toEqual([
            ['a', 400, 0],
            ['new', 300, 0],
            ['ghost', 180, 0],
        ]);
        const ghost = box.querySelector<HTMLElement>('[data-ghost]')!;
        expect(ghost.textContent).toBe('b');
        expect(ghost.getAttribute('aria-hidden')).toBe('true');
        expect(ghost.style.top).toBe('20px');
    });
    it('changes in place after a key press', () => {
        show(['a', 'b']);
        document.documentElement.dataset.input = 'keyboard';
        show(['new', 'a']);
        expect(played).toEqual([]);
        expect(box.querySelector('[data-ghost]')).toBeNull();
    });
});
