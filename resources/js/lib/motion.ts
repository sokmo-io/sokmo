/*
 * Motion helpers.
 *
 * Input modality: the root element carries data-input="keyboard" after a
 * key press and "pointer" after a pointer press or move. The stylesheet
 * uses it to drop motion from anything the keyboard started (J/K rows,
 * shortcuts, menus and dialogs opened with Enter): keyboard actions are
 * repeated many times a day and must feel instant.
 */

let installed = false;

export function trackInputModality(): void {
    if (installed || typeof document === 'undefined') {
        return;
    }
    installed = true;
    const root = document.documentElement;
    const set = (mode: 'keyboard' | 'pointer') => {
        if (root.dataset.input !== mode) {
            root.dataset.input = mode;
        }
    };
    document.addEventListener(
        'keydown',
        (event) => {
            // A modifier on its own (holding ⌘ before a click) is not a keyboard action.
            if (!['Shift', 'Control', 'Alt', 'Meta'].includes(event.key)) {
                set('keyboard');
            }
        },
        true,
    );
    document.addEventListener('pointerdown', () => set('pointer'), true);
    document.addEventListener('pointermove', () => set('pointer'), { capture: true, passive: true });
}

/** True when the last input was a key press (so whatever it opens should appear at once). */
export function keyboardInput(): boolean {
    return typeof document !== 'undefined' && document.documentElement.dataset.input === 'keyboard';
}

/*
 * First visits. A page's charts draw in and its cells fade in only the
 * first time the page is shown since the app loaded; after that they are
 * simply there (pages are revisited tens of times a day).
 */
const visited = new Set<string>();

export function isFirstVisit(page: string): boolean {
    return !visited.has(page);
}

export function markVisited(page: string): void {
    visited.add(page);
}

/** The curves of app.css, for the Web Animations API. */
export const EASE_OUT = 'cubic-bezier(0.23, 1, 0.32, 1)';

/** How far down a transform has an element at this moment, also halfway through a transition. */
export function shownDown(element: HTMLElement): number {
    const { transform } = getComputedStyle(element);
    return transform && transform !== 'none' ? new DOMMatrixReadOnly(transform).m42 : 0;
}

/** How far right `translate` has an element at this moment, also halfway through a transition. */
export function shownRight(element: HTMLElement): number {
    return parseFloat(getComputedStyle(element).translate) || 0;
}

/** Whether data that arrives may move: not with reduced motion, after a key press, or in a tab nobody sees. */
export function canMove(): boolean {
    return (
        typeof document !== 'undefined' &&
        !document.hidden &&
        !keyboardInput() &&
        !window.matchMedia?.('(prefers-reduced-motion: reduce)').matches
    );
}
