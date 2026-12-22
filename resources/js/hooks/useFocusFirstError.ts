import { useCallback, useEffect, useRef, type RefObject } from 'react';

/**
 * Moves focus to the first invalid control in `root` after a failed submit,
 * so keyboard and screen-reader users land on the problem (its error is read
 * through aria-describedby). Call the returned function whenever a submit
 * fails, from client checks or from the server's onError.
 *
 * It only acts after such a call, never while the user types and errors clear.
 */
export function useFocusFirstError(root: RefObject<HTMLElement | null>, errors: object): () => void {
    const wanted = useRef(false);

    useEffect(() => {
        if (!wanted.current || Object.keys(errors).length === 0) {
            return;
        }
        wanted.current = false;
        const invalid =
            root.current?.querySelector<HTMLElement>('[aria-invalid="true"]') ??
            root.current?.querySelector<HTMLElement>('[role="alert"]');
        // A group of choices takes no focus itself: use the chosen one, or the first.
        const target =
            invalid?.getAttribute('role') === 'radiogroup'
                ? (invalid.querySelector<HTMLElement>('input:checked') ?? invalid.querySelector<HTMLElement>('input'))
                : invalid;
        if (target) {
            if (target.getAttribute('role') === 'alert' && !target.hasAttribute('tabindex')) {
                target.setAttribute('tabindex', '-1');
            }
            target.focus();
        }
    }, [errors, root]);

    return useCallback(() => {
        wanted.current = true;
    }, []);
}
