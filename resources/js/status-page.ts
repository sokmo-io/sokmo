/*
 * Keeps an open status page fresh: it asks for the same page again every minute and swaps the
 * content. Without JavaScript the page reloads itself instead.
 */

const EVERY = 60_000;

let last = Date.now();

function ago(milliseconds: number): string {
    const seconds = Math.max(0, Math.round(milliseconds / 1000));
    if (seconds < 10) return 'just now';
    if (seconds < 60) return `${seconds} seconds ago`;
    const minutes = Math.floor(seconds / 60);
    if (minutes < 60) return minutes === 1 ? '1 minute ago' : `${minutes} minutes ago`;
    const hours = Math.floor(minutes / 60);
    return hours === 1 ? '1 hour ago' : `${hours} hours ago`;
}

function showAge(): void {
    const time = document.querySelector<HTMLTimeElement>('[data-updated]');
    if (time) {
        time.title ||= time.textContent;
        time.textContent = ago(Date.now() - Date.parse(time.dateTime));
    }
}

async function refresh(): Promise<void> {
    last = Date.now();
    const response = await fetch(location.pathname, { credentials: 'omit' }).catch(() => null);
    if (response?.status === 404) {
        // It was taken offline: show what a new visitor sees.
        location.reload();
        return;
    }
    if (!response?.ok) return;

    const next = new DOMParser().parseFromString(await response.text(), 'text/html');
    const fresh = next.getElementById('status');
    const shown = document.getElementById('status');
    if (!fresh || !shown) return;

    const focused = shown.contains(document.activeElement);
    const headline = fresh.dataset.headline ?? '';
    const changed = headline !== shown.dataset.headline;
    shown.replaceWith(fresh);
    document.title = next.title;
    if (focused) fresh.querySelector<HTMLElement>('footer a')?.focus({ preventScroll: true });
    if (changed) {
        const announce = document.getElementById('announce');
        if (announce) announce.textContent = headline;
    }
    showAge();
}

showAge();
setInterval(() => {
    showAge();
    if (!document.hidden && Date.now() - last >= EVERY) void refresh();
}, 5_000);
document.addEventListener('visibilitychange', () => {
    if (!document.hidden && Date.now() - last >= EVERY) void refresh();
});

export {};
