import { useEffect, useLayoutEffect, useState, type RefObject } from 'react';

const useIsoLayoutEffect = typeof window === 'undefined' ? useEffect : useLayoutEffect;

interface Box {
    left: number;
    right: number;
    top: number;
    bottom: number;
}

export interface Wire {
    d: string;
    /** Where it reaches its answer. */
    end: [number, number];
}

const BEND = 8;

/**
 * The lines from the browser to its answers. The answers stand below it on a desktop, beside it on a
 * tablet, and below it and further in on a phone. Where they are says which of the three it is.
 */
export function wiresBetween(screen: Box, answers: Box[]): Wire[] {
    if (answers.length < 2) return [];
    const below = answers[0].top === answers[1].top;
    const beside = !below && screen.right <= answers[0].left;
    return answers.map((box) => {
        const middle = Math.round((box.top + box.bottom) / 2);
        if (below) {
            const from = Math.round((screen.left + screen.right) / 2);
            const level = Math.round((screen.bottom + box.top) / 2);
            const x = Math.round((box.left + box.right) / 2);
            const way = x < from ? -1 : 1;
            return {
                d: `M${from} ${screen.bottom}V${level - BEND}Q${from} ${level} ${from + way * BEND} ${level}H${x - way * BEND}Q${x} ${level} ${x} ${level + BEND}V${box.top}`,
                end: [x, box.top],
            };
        }
        if (beside) {
            const from = Math.round((screen.top + screen.bottom) / 2);
            const level = Math.round((screen.right + box.left) / 2);
            const way = middle < from ? -1 : 1;
            const straight = Math.abs(middle - from) < 2 * BEND;
            return {
                d: straight
                    ? `M${screen.right} ${from}H${level}V${middle}H${box.left}`
                    : `M${screen.right} ${from}H${level - BEND}Q${level} ${from} ${level} ${from + way * BEND}V${middle - way * BEND}Q${level} ${middle} ${level + BEND} ${middle}H${box.left}`,
                end: [box.left, middle],
            };
        }
        const x = Math.round(screen.left + 13);
        return {
            d: `M${x} ${screen.bottom}V${middle - BEND}Q${x} ${middle} ${x + BEND} ${middle}H${box.left}`,
            end: [box.left, middle],
        };
    });
}

/** Measures the parts marked `data-screen` and `data-answer`, again whenever one of them changes its size. */
export function useWires(around: RefObject<HTMLElement | null>): Wire[] {
    const [wires, setWires] = useState<Wire[]>([]);
    useIsoLayoutEffect(() => {
        const element = around.current;
        const screen = element?.querySelector<HTMLElement>('[data-screen]');
        if (!element || !screen) return;
        const answers = [...element.querySelectorAll<HTMLElement>('[data-answer]')];
        // Offsets, not the place on the screen: a sheet that still rises is moved and not yet full size.
        const box = (part: HTMLElement): Box => ({
            left: part.offsetLeft,
            right: part.offsetLeft + part.offsetWidth,
            top: part.offsetTop,
            bottom: part.offsetTop + part.offsetHeight,
        });
        const measure = () => {
            if (element.offsetWidth > 0) setWires(wiresBetween(box(screen), answers.map(box)));
        };
        measure();
        if (typeof ResizeObserver === 'undefined') return;
        const observer = new ResizeObserver(measure);
        for (const part of [element, screen, ...answers]) observer.observe(part);
        return () => observer.disconnect();
    }, [around]);
    return wires;
}
