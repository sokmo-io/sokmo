import { useEffect, useRef, useState } from 'react';

/**
 * Whether a `position: sticky` heading has content under it. Put `mark` on an
 * empty element right before the heading and `head` on the heading itself.
 */
export function useStuck<Head extends HTMLElement>() {
    const mark = useRef<HTMLDivElement>(null);
    const head = useRef<Head>(null);
    const [stuck, setStuck] = useState(false);

    useEffect(() => {
        let observer: IntersectionObserver | undefined;
        let watched: number | null | undefined;
        function watch() {
            if (!mark.current || !head.current) return;
            const style = getComputedStyle(head.current);
            const top = style.position === 'sticky' ? Number.parseFloat(style.top) || 0 : null;
            if (top === watched) return;
            watched = top;
            observer?.disconnect();
            if (top === null) {
                setStuck(false);
                return;
            }
            // What is still below the screen counts as in view: a jump from there to above it is one change.
            observer = new IntersectionObserver(([entry]) => setStuck(!entry.isIntersecting), {
                rootMargin: `-${top}px 0px 1000000px 0px`,
            });
            observer.observe(mark.current);
        }
        watch();
        window.addEventListener('resize', watch);
        return () => {
            window.removeEventListener('resize', watch);
            observer?.disconnect();
        };
    }, []);

    return { mark, head, stuck };
}
