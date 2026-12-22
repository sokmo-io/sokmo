import { useCallback, useEffect, useRef, useState } from 'react';

import { canMove } from '@/lib/motion';

/** Every part of every chart that changes at the same moment moves on one clock of this length. */
export const MORPH_MS = 480;

/** What a chart draws: its items, the stretch of them that fills the width, and its scales. */
export interface Frame<T> {
    items: T[];
    /** Places in `items`, between two items while the chart moves, or moments when the series is `timed`. */
    start: number;
    end: number;
    scale: number[];
}

export interface Series<T> {
    /** What an item stands for (a time, a day). Without it the chart changes in place. */
    key: (item: T) => string | number | null | undefined;
    /** An item on its way from one reading to another. */
    blend: (from: T, to: T, k: number) => T;
    /** Items stand at their own time, and a frame starts and ends at a moment. */
    timed?: boolean;
}

const mix = (from: number, to: number, k: number) => from + (to - from) * k;

/** cubic-bezier(0.77, 0, 0.175, 1), approximated: a quart ease-in-out. */
export function ease(t: number): number {
    return t < 0.5 ? 8 * t ** 4 : 1 - (-2 * t + 2) ** 4 / 2;
}

/**
 * Both sets of items in one row, and the place in it of each item of either set. Null when they have nothing in
 * common or in another order, because then there is no way from one to the other.
 */
export function joinItems<T>(from: T[], to: T[], key: Series<T>['key']) {
    const places = new Map(to.map((item, index) => [key(item), index]));
    if (places.size !== to.length || places.has(null) || places.has(undefined)) return null;
    const row: Array<{ from?: T; to?: T }> = [];
    const fromAt: number[] = [];
    const toAt: number[] = [];
    let next = 0;
    const take = (until: number) => {
        for (; next < until; next++) toAt.push(row.push({ to: to[next] }) - 1);
    };
    let shared = 0;
    for (const item of from) {
        const place = places.get(key(item));
        if (place === undefined) {
            fromAt.push(row.push({ from: item }) - 1);
            continue;
        }
        if (place < next) return null;
        take(place);
        const at = row.push({ from: item, to: to[place] }) - 1;
        fromAt.push(at);
        toAt.push(at);
        next = place + 1;
        shared++;
    }
    take(to.length);
    return shared > 0 ? { row, fromAt, toAt } : null;
}

/** A place between two items, or past the last one, in the joined row. */
function placeIn(at: number[], place: number): number {
    const index = Math.min(Math.max(Math.floor(place), 0), at.length - 1);
    const rest = place - index;
    const following = index + 1 < at.length ? at[index + 1] : at[index] + 1;
    return at[index] + rest * (following - at[index]);
}

export interface Morph<T> {
    at: (t: number) => Frame<T>;
    /** Where an item of the new set is while the chart moves. */
    place: (index: number) => number;
}

export function morphBetween<T>(from: Frame<T>, to: Frame<T>, { key, blend, timed }: Series<T>): Morph<T> | null {
    if (from.scale.length !== to.scale.length) return null;
    const joined = joinItems(from.items, to.items, key);
    if (!joined) return null;
    const { row, fromAt, toAt } = joined;
    const inRow = (places: number[], place: number) => (timed ? place : placeIn(places, place));
    const start = [inRow(fromAt, from.start), inRow(toAt, to.start)];
    const end = [inRow(fromAt, from.end), inRow(toAt, to.end)];
    return {
        at(t) {
            const k = ease(t);
            return {
                items: row.map((item) =>
                    item.from && item.to ? blend(item.from, item.to, k) : (item.to ?? item.from!),
                ),
                start: mix(start[0], start[1], k),
                end: mix(end[0], end[1], k),
                scale: to.scale.map((value, index) => mix(from.scale[index], value, k)),
            };
        },
        place: (index) => toAt[index] ?? index,
    };
}

/**
 * The frame to draw now. When `target` changes, the chart goes there from what it shows at that moment, also in
 * the middle of an earlier change. `same` tells two frames apart from a render that changed nothing.
 */
export function useMorph<T>(target: Frame<T>, series: Series<T>, same: (a: Frame<T>, b: Frame<T>) => boolean) {
    const goal = useRef(target);
    const morph = useRef<(Morph<T> & { t: number }) | null>(null);
    const [run, setRun] = useState(0);
    const [, draw] = useState(0);

    const changed = goal.current !== target && !same(goal.current, target);
    // Before the first frame with the new data, so that it never shows a finished chart that then jumps back.
    if (changed) {
        const shown = morph.current ? morph.current.at(morph.current.t) : goal.current;
        const next = canMove() ? morphBetween(shown, target, series) : null;
        morph.current = next && { ...next, t: 0 };
        setRun(run + 1);
    }
    goal.current = target;

    useEffect(() => {
        if (!morph.current) return;
        let request = 0;
        let began: number | null = null;
        const tick = (now: number) => {
            if (!morph.current) return;
            // Charts that change together get the same time for their first frame.
            began ??= now;
            morph.current.t = Math.min(1, (now - began) / MORPH_MS);
            if (morph.current.t === 1) morph.current = null;
            else request = requestAnimationFrame(tick);
            draw((count) => count + 1);
        };
        request = requestAnimationFrame(tick);
        return () => cancelAnimationFrame(request);
    }, [run]);

    const place = useCallback((index: number) => morph.current?.place(index) ?? index, []);
    return { frame: morph.current ? morph.current.at(morph.current.t) : target, place, moving: morph.current !== null };
}
