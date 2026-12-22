import { useEffect, type RefObject } from 'react';

/** Closes a menu that opens in place: on Escape, which returns focus to its button, or when a click or Tab leaves it. */
export function useDismiss(ref: RefObject<HTMLElement | null>, open: boolean, close: () => void) {
    useEffect(() => {
        if (!open) {
            return;
        }
        const onLeave = (event: Event) => {
            if (!ref.current?.contains(event.target as Node)) {
                close();
            }
        };
        const onKey = (event: KeyboardEvent) => {
            if (event.key === 'Escape') {
                event.preventDefault();
                close();
                ref.current?.querySelector<HTMLElement>('button')?.focus();
            }
        };
        document.addEventListener('pointerdown', onLeave);
        document.addEventListener('focusin', onLeave);
        document.addEventListener('keydown', onKey);
        return () => {
            document.removeEventListener('pointerdown', onLeave);
            document.removeEventListener('focusin', onLeave);
            document.removeEventListener('keydown', onKey);
        };
    }, [ref, open, close]);
}
