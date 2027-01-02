import { HttpResponseError, type HttpClient } from '@inertiajs/core';
import { router } from '@inertiajs/react';

import { expiredPage, promptReload } from './panelHttp';
import { dismissToast, notify } from './toasts';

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

/** The error or the answer of each write, with what was sent. Inertia's events do not say which request they are about. */
const writes = new WeakMap<object, string>();
const nameOf = (method: string, url: string) => `${method} ${url}`;

/** Remembers which answers belong to a write, for the events that Inertia sends about them. */
export function writesClient(client: HttpClient): HttpClient {
    return {
        async request(config) {
            if (config.method === 'get') return client.request(config);
            const name = nameOf(config.method, config.url);
            try {
                const response = await client.request(config);
                writes.set(response.headers, name);
                return response;
            } catch (error) {
                if (error instanceof HttpResponseError) writes.set(error.response.headers, name);
                else if (error instanceof Error) writes.set(error, name);
                throw error;
            }
        },
    };
}

let unconfirmed: { write: string; toast: number } | undefined;

function forgetUnconfirmed() {
    if (unconfirmed) dismissToast(unconfirmed.toast);
    unconfirmed = undefined;
}

/** It may have gone through, so it is never sent again from here, and nothing says that it failed. */
function notConfirmed(write: string) {
    forgetUnconfirmed();
    const toast = notify(
        'warning',
        'Sokmo could not confirm this change. Check whether it is there before you try again.',
        { lasting: true, action: { label: 'Refresh', onSelect: () => router.reload() } },
    );
    unconfirmed = { write, toast };
}

export function watchPanelConnection() {
    let destination: URL | undefined;
    router.on('start', ({ detail: { visit } }) => {
        if (unconfirmed?.write === nameOf(visit.method, visit.url?.href)) forgetUnconfirmed();
        if (!visit.async && !visit.prefetch) destination = visit.method === 'get' ? visit.url : undefined;
    });
    router.on('finish', ({ detail: { visit } }) => {
        if (visit.url === destination) destination = undefined;
    });
    function failed(about?: object) {
        const write = about && writes.get(about);
        if (write) return notConfirmed(write);
        const url = destination;
        // Only the page that somebody opens is asked for again. For a poll, refresh the current page.
        panelUnavailable(url ? () => router.visit(url) : () => router.reload());
    }
    router.on('networkError', (event) => {
        event.preventDefault();
        failed(event.detail.error);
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
        failed(headers);
    });
    router.on('success', panelConnected);
}
