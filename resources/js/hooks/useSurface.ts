import { useEffect, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from 'react';

/** Kept free between a surface and the edge of the screen. */
const EDGE = 8;

const clamp = (value: number, min: number, max: number) => Math.max(min, Math.min(value, max));

/** Makes a surface at `left`, `top` scale out of its point nearest to the trigger. */
export function growFrom(surface: HTMLElement, trigger: DOMRect, left: number, top: number): void {
    const x = clamp(trigger.left + trigger.width / 2 - left, 0, surface.offsetWidth);
    const y = clamp(trigger.top + trigger.height / 2 - top, 0, surface.offsetHeight);
    surface.style.transformOrigin = `${x}px ${y}px`;
}

/**
 * Keeps a surface that hangs under its trigger on the screen: above the trigger when there is no room
 * below, and shifted sideways at the edge. CSS anchor positioning can flip it too, but only Chrome
 * tells the stylesheet that it did, and the transform origin has to flip along.
 */
function place(surface: HTMLElement, trigger: HTMLElement): void {
    const { style } = surface;
    style.top = style.bottom = style.translate = '';
    const box = trigger.getBoundingClientRect();
    // From the layout, because the surface's own box is already scaled down for its opening.
    const { offsetWidth: width, offsetHeight: height } = surface;
    const parent = surface.offsetParent?.getBoundingClientRect();
    let left = (parent?.left ?? 0) + surface.offsetLeft;
    let top = (parent?.top ?? 0) + surface.offsetTop;

    if (getComputedStyle(surface).position === 'absolute') {
        // The page's scroll padding is what its fixed bars cover.
        const bars = getComputedStyle(document.documentElement);
        const gap = top - box.bottom;
        const below = window.innerHeight - (parseFloat(bars.scrollPaddingBottom) || 0) - EDGE - top;
        const above = box.top - gap - (parseFloat(bars.scrollPaddingTop) || 0) - EDGE;
        if (height > below && above > below) {
            style.top = 'auto';
            style.bottom = `calc(100% + ${gap}px)`;
            top = box.top - gap - height;
        }
        const shift = clamp(left, EDGE, Math.max(EDGE, window.innerWidth - width - EDGE)) - left;
        if (shift) style.translate = `${shift}px`;
        left += shift;
    }
    growFrom(surface, box, left, top);
}

/**
 * The one way a dialog, menu, popover or tooltip opens and closes. Pass what it shows, or something
 * falsy to close it. What it showed last stays on screen, unchanged, until the exit in app.css is over
 * ([data-closing]); meanwhile it is inert, so it takes no clicks, keys or focus. Without a transition
 * (keyboard, an old browser) it goes at once. With a `trigger` it is also placed next to it.
 */
export function useSurface(
    ref: RefObject<HTMLElement | null>,
    content: ReactNode,
    trigger?: RefObject<HTMLElement | null>,
): ReactNode {
    const open = Boolean(content);
    const last = useRef(content);
    if (open) last.current = content;
    const [present, setPresent] = useState(open);
    if (open && !present) setPresent(true);

    // Before the paint, so it never shows in the wrong place, and before anything moves focus into it.
    useLayoutEffect(() => {
        const surface = ref.current;
        if (!open || !surface) return;
        surface.removeAttribute('data-closing');
        surface.removeAttribute('inert');
        if (trigger?.current) place(surface, trigger.current);
    }, [open, ref, trigger]);

    useEffect(() => {
        if (open || !present) return;
        const surface = ref.current;
        surface?.setAttribute('data-closing', '');
        surface?.setAttribute('inert', '');
        const exit = surface?.getAnimations?.() ?? [];
        if (exit.length === 0) {
            setPresent(false);
            return;
        }
        let reopened = false;
        void Promise.allSettled(exit.map((animation) => animation.finished)).then(() => {
            if (!reopened) setPresent(false);
        });
        return () => {
            reopened = true;
        };
    }, [open, present, ref]);

    return open ? content : present ? last.current : null;
}
