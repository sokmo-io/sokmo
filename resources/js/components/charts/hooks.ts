import { useCallback, useEffect, useLayoutEffect, useRef, useState, type RefCallback, type RefObject } from 'react';

import { useReducedMotion } from '@/hooks/useReducedMotion';

const useIsoLayoutEffect = typeof window === 'undefined' ? useEffect : useLayoutEffect;

/** The element's width in CSS pixels, kept up to date as it resizes, and measured again when it comes back. */
export function useWidth<T extends HTMLElement>(): [RefCallback<T>, number] {
    const [width, setWidth] = useState(0);
    const ref = useCallback((element: T | null) => {
        if (!element) {
            return;
        }
        // Hidden, it is 0 wide. It keeps the last width, so it is not empty for a moment when it comes back.
        const measured = (next: number) => setWidth((last) => next || last);
        measured(element.clientWidth);
        if (typeof ResizeObserver === 'undefined') {
            return;
        }
        const observer = new ResizeObserver(([entry]) => measured(Math.round(entry.contentRect.width)));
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
 * A number that counts up to its value once, over 280 ms on the panel's
 * ease-out curve, the first time it is shown on a page's first visit
 * (inside data-intro). Any other time, and on later changes (a poll), it
 * shows the value at once. The second value is true until that is over.
 */
export function useCountUp(value: number, run: boolean, ref: RefObject<Element | null>): [number, boolean] {
    const reduced = useReducedMotion();
    const [shown, setShown] = useState(value);
    const done = useRef(reduced);
    const [counting, setCounting] = useState(!reduced);
    const started = useRef(false);
    useIsoLayoutEffect(() => {
        // Decide once, before the first paint: count up only on a page's first visit.
        if (!started.current) {
            started.current = true;
            if (!done.current && ref.current?.closest('[data-intro]')) {
                setShown(0);
            } else {
                done.current = true;
                setCounting(false);
            }
        }
    }, []);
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
            // The first frame can carry a time from before `start`.
            const t = Math.min(1, Math.max(0, now - start) / 280);
            // cubic-bezier(0.23, 1, 0.32, 1), approximated: a quint ease-out.
            const eased = 1 - Math.pow(1 - t, 5);
            // Half a site is never up: a whole number stays whole on the way.
            setShown(Number.isInteger(value) ? Math.round(value * eased) : value * eased);
            if (t < 1) {
                frame = requestAnimationFrame(tick);
            } else {
                done.current = true;
                setCounting(false);
            }
        };
        frame = requestAnimationFrame(tick);
        return () => cancelAnimationFrame(frame);
    }, [value, run]);
    return counting ? [shown, true] : [value, false];
}
