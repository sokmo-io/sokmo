import { expiredPage, promptReload } from './panelHttp';
import { router } from '@inertiajs/react';

let banner: HTMLDivElement | undefined;
let timer: number | undefined;
let delay = 2000;
let retry: (() => void) | undefined;

export function panelConnected() {
    window.clearTimeout(timer);
    timer = undefined;
    retry = undefined;
    delay = 2000;
    banner?.remove();
    banner = undefined;
}

export function panelUnavailable(read: () => void) {
    if (!banner) {
        banner = document.createElement('div');
        banner.setAttribute('role', 'alert');
        banner.className =
            'mx-auto my-2 flex w-full max-w-xl items-center justify-between gap-3 rounded-lg border border-attention-line bg-panel px-4 py-3 text-ui text-fg shadow-overlay';
        banner.textContent = "Can't reach the Sokmo panel. Your apps keep running. Retrying…";
        const button = document.createElement('button');
        button.type = 'button';
        button.className = 'shrink-0 font-medium text-accent-fg underline';
        button.textContent = 'Try again';
        button.onclick = tryAgain;
        banner.append(button);
        const slot = document.querySelector('#connection-notice') ?? document.body;
        const dialog = document.querySelector('dialog[open]');
        if (dialog) {
            const notice = banner;
            dialog.append(notice);
            dialog.addEventListener(
                'close',
                () => {
                    if (banner === notice) slot.prepend(notice);
                },
                { once: true },
            );
        } else slot.prepend(banner);
    }
    retry ??= read;
    timer ??= window.setTimeout(tryAgain, delay);
}

function tryAgain() {
    window.clearTimeout(timer);
    timer = undefined;
    delay = Math.min(30000, delay * 2);
    retry?.();
}

export function watchPanelConnection() {
    let destination: URL | undefined;
    router.on('start', ({ detail: { visit } }) => {
        if (!visit.async && !visit.prefetch) destination = visit.method === 'get' ? visit.url : undefined;
    });
    router.on('finish', ({ detail: { visit } }) => {
        if (visit.url === destination) destination = undefined;
    });
    function failed() {
        const url = destination;
        // Only GETs can be replayed. After an interrupted write, refresh the current page.
        panelUnavailable(url ? () => router.visit(url) : () => router.reload());
    }
    router.on('networkError', (event) => {
        event.preventDefault();
        failed();
    });
    router.on('httpException', (event) => {
        const { headers, status } = event.detail.response;
        if (expiredPage(status, headers)) {
            event.preventDefault();
            panelConnected();
            promptReload();
            return;
        }
        if (headers['x-inertia'] && (status < 502 || status > 504)) {
            panelConnected();
            return;
        }
        event.preventDefault();
        failed();
    });
    router.on('success', panelConnected);
}
