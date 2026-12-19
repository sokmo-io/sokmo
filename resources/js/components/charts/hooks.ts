import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from 'react';

import { useReducedMotion } from '@/hooks/useReducedMotion';

const useIsoLayoutEffect = typeof window === 'undefined' ? useEffect : useLayoutEffect;

/** The element's width in CSS pixels, kept up to date as it resizes. */
export function useWidth<T extends HTMLElement>(): [RefObject<T | null>, number] {
    const ref = useRef<T>(null);
    const [width, setWidth] = useState(0);
    useIsoLayoutEffect(() => {
        const element = ref.current;
        if (!element) {
            return;
        }
        setWidth(element.clientWidth);
        if (typeof ResizeObserver === 'undefined') {
            return;
        }
        const observer = new ResizeObserver(([entry]) => setWidth(Math.round(entry.contentRect.width)));
        observer.observe(element);
        return () => observer.disconnect();
    }, []);
    return [ref, width];
}

/**
 * True once the element has scrolled into view, so a chart draws in when it
 * is first seen rather than off screen. Always true with reduced motion.
 */
export function useSeen<T extends Element>(ref: RefObject<T | null>): boolean {
    const reduced = useReducedMotion();
    const [seen, setSeen] = useState(false);
    useEffect(() => {
        if (seen || reduced) {
            return;
        }
        const element = ref.current;
        if (!element || typeof IntersectionObserver === 'undefined') {
            setSeen(true);
            return;
        }
        const observer = new IntersectionObserver(
            (entries) => {
                if (entries.some((entry) => entry.isIntersecting)) {
                    setSeen(true);
                    observer.disconnect();
                }
            },
            { rootMargin: '0px 0px -10% 0px' },
        );
        observer.observe(element);
        return () => observer.disconnect();
    }, [ref, seen, reduced]);
    return seen || reduced;
}

/**
 * A number that counts up to its value once, over 600 ms, the first time it
 * is shown. Later changes (a poll) jump straight to the new value.
 */
export function useCountUp(value: number, run: boolean): number {
    const reduced = useReducedMotion();
    const [shown, setShown] = useState(reduced ? value : 0);
    const done = useRef(reduced);
    useEffect(() => {
        if (done.current) {
            setShown(value);
            return;
        }
        if (!run) {
            return;
        }
        let frame = 0;
        const start = performance.now();
        const tick = (now: number) => {
            const t = Math.min(1, (now - start) / 600);
            // The panel's one ease-out curve, approximated: fast start, soft landing.
            const eased = 1 - Math.pow(1 - t, 3);
            setShown(value * eased);
            if (t < 1) {
                frame = requestAnimationFrame(tick);
            } else {
                done.current = true;
            }
        };
        frame = requestAnimationFrame(tick);
        return () => cancelAnimationFrame(frame);
    }, [value, run]);
    return shown;
}
