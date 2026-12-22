import { useEffect, type RefObject } from 'react';

/** Closes a menu that opens in place: on Escape, which returns focus to its button, or a click anywhere else. */
export function useDismiss(ref: RefObject<HTMLElement | null>, open: boolean, close: () => void) {
    useEffect(() => {
        if (!open) {
            return;
        }
        const onPointer = (event: PointerEvent) => {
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
        document.addEventListener('pointerdown', onPointer);
        document.addEventListener('keydown', onKey);
        return () => {
            document.removeEventListener('pointerdown', onPointer);
            document.removeEventListener('keydown', onKey);
        };
    }, [ref, open, close]);
}
