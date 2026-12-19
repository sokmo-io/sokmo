/*
 * One polite live region for the whole panel, so a small confirmation
 * ("Copied b7e21d0") is spoken without each control carrying its own region.
 */

let region: HTMLElement | null = null;

export function announce(message: string): void {
    if (typeof document === 'undefined') {
        return;
    }
    if (!region || !region.isConnected) {
        region = document.createElement('div');
        region.setAttribute('role', 'status');
        region.setAttribute('aria-live', 'polite');
        region.className = 'sr-only';
        document.body.appendChild(region);
    }
    // Clear first so the same message twice is read twice.
    region.textContent = '';
    const node = region;
    window.setTimeout(() => {
        node.textContent = message;
    }, 30);
}
