import { useCallback, useLayoutEffect, useRef } from 'react';

import { canMove, EASE_OUT } from '@/lib/motion';

const MOVE_MS = 400;
const ENTER_MS = 300;
const LEAVE_MS = 180;
const STAGGER_MS = 30;
const STAGGER_CAP_MS = 240;

export interface Box {
    left: number;
    top: number;
    width: number;
    height: number;
}
export type Boxes = Map<string, Box>;

/** What has to move between two states of a list. Both maps are in the order of the list. */
export function planMotion(before: Boxes, after: Boxes) {
    const order = new Map([...before.keys()].map((id, index) => [id, index]));
    const left = [...order.keys()].filter((id) => !after.has(id));
    const moved = [...after].flatMap(([id, to]) => {
        const from = before.get(id);
        const dx = from ? from.left - to.left : 0;
        const dy = from ? from.top - to.top : 0;
        return Math.abs(dx) >= 1 || Math.abs(dy) >= 1 ? [{ id, dx, dy }] : [];
    });
    // A gap closes once the row that left it is gone.
    const firstGap = left.length ? order.get(left[0])! : Infinity;
    const wait = moved.some(({ id }) => order.get(id)! > firstGap) ? LEAVE_MS : 0;
    const entered = [...after.keys()]
        .filter((id) => !before.has(id))
        .map((id, index) => ({ id, delay: wait + Math.min(index * STAGGER_MS, STAGGER_CAP_MS) }));
    return { left, moved, entered, wait };
}

/**
 * Moves the rows of a live list when its data changes: rows travel to their new place, new ones fade in and rise,
 * removed ones fade before the gap closes. Put the ref on a positioned element around the rows and `data-item={id}`
 * on each row. Nothing moves on the first load or when `view` changes (a sort, a filter, another page).
 */
export function useListMotion<T extends HTMLElement>(ids: ReadonlyArray<string | number>, view = '') {
    const root = useRef<T | null>(null);
    const last = useRef<{ key: string; view: string } | null>(null);
    const before = useRef<{ boxes: Boxes; rows: Map<string, HTMLElement> } | null>(null);
    const running = useRef<Animation[]>([]);
    const key = ids.join('|');

    // Read while rendering: the page still shows the old rows, at the place a running move has them.
    if (last.current?.key !== key || last.current.view !== view) {
        const still = !last.current || last.current.view !== view || !root.current || !canMove();
        before.current = still ? null : measure(root.current!);
        last.current = { key, view };
    }

    useLayoutEffect(() => {
        const list = root.current;
        const old = before.current;
        before.current = null;
        running.current.forEach((animation) => animation.cancel());
        running.current = [];
        if (!list || !old || old.rows.size === 0) return;
        const now = measure(list);
        const plan = planMotion(old.boxes, now.boxes);
        const base = list.getBoundingClientRect();
        const seen = (box?: Box) =>
            box && base.top + box.top < window.innerHeight && base.top + box.top + box.height > 0;
        const play = (row: HTMLElement, from: Keyframe, duration: number, delay: number) =>
            running.current.push(row.animate([from, {}], { duration, delay, easing: EASE_OUT, fill: 'backwards' }));

        for (const { id, dx, dy } of plan.moved) {
            if (seen(old.boxes.get(id)) || seen(now.boxes.get(id))) {
                play(now.rows.get(id)!, { transform: `translate(${dx}px, ${dy}px)` }, MOVE_MS, plan.wait);
            }
        }
        for (const { id, delay } of plan.entered) {
            if (seen(now.boxes.get(id))) {
                play(now.rows.get(id)!, { opacity: 0, transform: 'translateY(8px)' }, ENTER_MS, delay);
            }
        }
        for (const id of plan.left) {
            if (seen(old.boxes.get(id))) fadeOut(list, old.rows.get(id)!, old.boxes.get(id)!);
        }
    }, [key, view]);

    return useCallback((element: T | null) => {
        root.current = element;
    }, []);
}

/** The rows and their places inside the list, so that a list that moves as a whole counts as still. */
function measure(list: HTMLElement) {
    const base = list.getBoundingClientRect();
    const boxes: Boxes = new Map();
    const rows = new Map<string, HTMLElement>();
    for (const row of list.querySelectorAll<HTMLElement>('[data-item]')) {
        if (row.checkVisibility && !row.checkVisibility({ visibilityProperty: true })) continue;
        const { left, top, width, height } = row.getBoundingClientRect();
        boxes.set(row.dataset.item!, { left: left - base.left, top: top - base.top, width, height });
        rows.set(row.dataset.item!, row);
    }
    return { boxes, rows };
}

/** React has removed the row, so a copy fades in its place. */
function fadeOut(list: HTMLElement, row: HTMLElement, { left, top, width, height }: Box) {
    const ghost = row.cloneNode(true) as HTMLElement;
    ghost.removeAttribute('data-item');
    for (const element of [ghost, ...ghost.querySelectorAll('[id]')]) element.removeAttribute('id');
    ghost.dataset.ghost = '';
    ghost.setAttribute('aria-hidden', 'true');
    ghost.inert = true;
    Object.assign(ghost.style, {
        position: 'absolute',
        margin: '0',
        left: `${left - list.clientLeft + list.scrollLeft}px`,
        top: `${top - list.clientTop + list.scrollTop}px`,
        width: `${width}px`,
        height: `${height}px`,
    });
    list.append(ghost);
    const fade = ghost.animate([{ opacity: 1 }, { opacity: 0 }], { duration: LEAVE_MS, easing: EASE_OUT });
    fade.onfinish = fade.oncancel = () => ghost.remove();
}
