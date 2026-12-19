import type { KeyboardEvent } from 'react';

const focusable =
    'a[href], button:not([disabled]), input:not([disabled]):not([type="hidden"]), select:not([disabled]), textarea:not([disabled]), summary, [tabindex]:not([tabindex="-1"])';

/**
 * Keeps Tab and Shift+Tab inside `container`: past the last control focus
 * wraps to the first, and back. A native modal <dialog> already makes the
 * page inert, but lets focus leave to the browser's own toolbar; this keeps
 * keyboard users in the dialog until they close it.
 */
export function trapTab(event: KeyboardEvent<HTMLElement>, container: HTMLElement | null): void {
    if (event.key !== 'Tab' || !container) {
        return;
    }
    const items = [...container.querySelectorAll<HTMLElement>(focusable)].filter(
        (element) => element.offsetParent !== null || element === document.activeElement,
    );
    if (items.length === 0) {
        event.preventDefault();
        return;
    }
    const first = items[0];
    const last = items[items.length - 1];
    if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
    }
}
