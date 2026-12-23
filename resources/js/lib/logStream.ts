import { http } from '@inertiajs/react';

import { responseStatus } from '@/lib/panelHttp';

/** What an open log says about itself. `paused` is the reader's own choice and not in here. */
export type StreamState =
    | 'opening'
    | 'live'
    /** The panel cannot be reached. */
    | 'reconnecting'
    /** The panel is there, but the server does not answer it. */
    | 'silent'
    | 'unreadable'
    | 'missing'
    /** Nobody touched the page for a long time. */
    | 'stopped'
    | 'signed-out'
    | 'access'
    | 'removed'
    | 'agent'
    | 'limit-logs'
    | 'limit-person';

export interface StreamLine {
    t: string;
    msg: string;
    /** What the journal says about a line of a server's own log. */
    level?: 'warn' | 'err';
}

export interface StreamBatch {
    lines: StreamLine[];
    /** Lines in front of these that the panel left out. */
    skipped: number;
    /** The page starts again from these lines, because earlier ones are missing. */
    start: 'gone' | 'behind' | null;
}

interface Listener {
    onState: (state: StreamState) => void;
    /** Before the first lines: how many come now, and whether older ones exist. */
    onOpen: (waiting: number, partial: boolean) => void;
    onLines: (batch: StreamBatch) => void;
}

const HIDDEN_FOR = 30_000;
export const UNTOUCHED_FOR = 30 * 60_000;
const LONGEST_PAUSE = 30_000;
const touches = ['pointerdown', 'pointermove', 'keydown', 'wheel', 'touchmove'] as const;

/**
 * Follows one log over server-sent events. It connects again by itself after the last entry it got, rests
 * while the tab is hidden, and stops when nobody has touched the page for half an hour.
 */
export function followLog(url: string, listener: Listener) {
    let source: EventSource | null = null;
    let cursor = '';
    let failures = 0;
    let over = false;
    let resting = false;
    let touched = Date.now();
    let retry = 0;
    let rest = 0;
    let idle = 0;

    const address = (extra: Record<string, string> = {}) => {
        const params = new URLSearchParams({ ...(cursor && { after: cursor }), ...extra });
        return params.size ? `${url}&${params}` : url;
    };

    function close() {
        window.clearTimeout(retry);
        source?.close();
        source = null;
    }

    function finish(state: StreamState) {
        close();
        over = true;
        listener.onState(state);
    }

    function open() {
        close();
        if (over || resting) return;
        const stream = new EventSource(address());
        source = stream;
        stream.addEventListener('state', (event: MessageEvent<string>) => {
            const { state, waiting, partial } = JSON.parse(event.data) as {
                state: StreamState;
                waiting: number;
                partial: boolean;
            };
            failures = 0;
            // Lines can be there although the server does not answer now.
            if (waiting > 0 || state === 'live' || state === 'missing') listener.onOpen(waiting, partial);
            listener.onState(state);
        });
        stream.addEventListener('lines', (event: MessageEvent<string>) => {
            cursor = event.lastEventId || cursor;
            listener.onLines(JSON.parse(event.data) as StreamBatch);
        });
        stream.addEventListener('end', (event: MessageEvent<string>) => {
            const { reason } = JSON.parse(event.data) as { reason: StreamState | 'renew' };
            close();
            if (reason === 'renew') retry = window.setTimeout(open, 100);
            else if (reason === 'access') void check();
            else finish(reason);
        });
        // The browser's own way of connecting again gives up on some answers and never says why.
        stream.onerror = () => {
            close();
            listener.onState('reconnecting');
            if (failures++ > 0) void check();
            else later();
        };
    }

    function later() {
        window.clearTimeout(retry);
        retry = window.setTimeout(open, Math.min(1000 * 2 ** (failures - 1), LONGEST_PAUSE));
    }

    /** An EventSource cannot say why it did not open. */
    async function check() {
        try {
            await http.getClient().request({
                method: 'get',
                url: address({ probe: '1' }),
                headers: { Accept: 'application/json' },
            });
        } catch (error) {
            const status = responseStatus(error);
            if (over) return;
            if (status === 401 || status === 419) return finish('signed-out');
            if (status === 403) return finish('access');
            if (status === 404) return finish('removed');
        }
        if (over || source) return;
        failures = Math.max(failures, 1);
        later();
    }

    function onVisibility() {
        window.clearTimeout(rest);
        if (document.hidden) {
            rest = window.setTimeout(() => {
                resting = true;
                close();
            }, HIDDEN_FOR);
        } else if (resting) {
            resting = false;
            open();
        }
    }

    function onOnline() {
        if (!over && !source) open();
    }

    function onTouch() {
        touched = Date.now();
    }

    function watchIdle() {
        idle = window.setTimeout(
            () => {
                if (over) return;
                if (Date.now() - touched >= UNTOUCHED_FOR) finish('stopped');
                else watchIdle();
            },
            Math.max(1000, touched + UNTOUCHED_FOR - Date.now()),
        );
    }

    document.addEventListener('visibilitychange', onVisibility);
    window.addEventListener('online', onOnline);
    for (const name of touches) window.addEventListener(name, onTouch, { capture: true, passive: true });
    watchIdle();
    if (document.hidden) onVisibility();
    open();

    return {
        /** Starts again after it stopped, from the last entry. */
        resume() {
            window.clearTimeout(idle);
            over = false;
            failures = 0;
            onTouch();
            watchIdle();
            listener.onState('opening');
            open();
        },
        end() {
            over = true;
            close();
            window.clearTimeout(rest);
            window.clearTimeout(idle);
            document.removeEventListener('visibilitychange', onVisibility);
            window.removeEventListener('online', onOnline);
            for (const name of touches) window.removeEventListener(name, onTouch, { capture: true });
        },
    };
}
