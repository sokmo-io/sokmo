/*
 * The toast store. It has no provider, so any code can raise a toast:
 * notify('error', 'Couldn’t reach the clipboard.').
 */

export type ToastKind = 'success' | 'started' | 'info' | 'warning' | 'error' | 'loading';

export interface ToastAction {
    label: string;
    /** Gets the toast's id, so the work it starts can report back in the same toast. */
    onSelect: (id: number) => void;
}

export interface ToastItem {
    id: number;
    kind: ToastKind;
    message: string;
    action?: ToastAction;
    /** Stays until the person closes it. */
    lasting?: boolean;
    /** How many times the same message was raised. */
    count: number;
    /** Changes whenever there is something new to read. */
    revision: number;
    /** Highest is in front; 0 while it waits for a place. */
    order: number;
    leaving: boolean;
}

export type PauseReason = 'hover' | 'focus' | 'touch' | 'hidden';

export const MAX_VISIBLE = 3;
export const MIN_LOADING_MS = 600;
export const MIN_AFTER_PAUSE_MS = 1000;
/** How long a toast takes to leave (the stylesheet's --dur-exit). */
export const LEAVE_MS = 140;

interface Clock {
    left: number;
    startedAt: number;
    timer?: ReturnType<typeof setTimeout>;
}

/** The visible toasts and the queue behind them, oldest first. */
let items: ToastItem[] = [];
let visible: ToastItem[] = [];
let sequence = 0;
/** Ids up to this one belong to a workspace the user left. */
let clearedUpTo = 0;
const listeners = new Set<() => void>();
const clocks = new Map<number, Clock>();
const loadingSince = new Map<number, number>();
const results = new Map<number, ReturnType<typeof setTimeout>>();
const paused = new Set<PauseReason>();

/** Time to read the message, or null for a toast that waits for its result. */
export function toastDuration(kind: ToastKind, message: string, hasAction = false): number | null {
    if (kind === 'loading') return null;
    const reading = Math.min(10_000, Math.max(4000, 1800 + 55 * message.length));
    const slow = kind === 'error' || kind === 'warning' ? reading * 1.5 : reading;
    return hasAction ? Math.max(6000, slow) : slow;
}

export function subscribeToasts(listener: () => void): () => void {
    listeners.add(listener);
    return () => listeners.delete(listener);
}

export const getToasts = () => visible;

function start(id: number, clock: Clock) {
    clock.startedAt = performance.now();
    clock.timer = setTimeout(() => dismissToast(id), clock.left);
}

function stop(clock: Clock) {
    if (clock.timer === undefined) return;
    clearTimeout(clock.timer);
    clock.timer = undefined;
    clock.left -= performance.now() - clock.startedAt;
}

function forgetClock(id: number) {
    clearTimeout(clocks.get(id)?.timer);
    clocks.delete(id);
}

function commit(next: ToastItem[]) {
    items = next.map((item, index) => {
        if (index >= MAX_VISIBLE) return item;
        const shown = item.order === 0 ? { ...item, order: ++sequence } : item;
        if (shown.kind === 'loading' && !loadingSince.has(shown.id)) loadingSince.set(shown.id, performance.now());
        const left = shown.lasting ? null : toastDuration(shown.kind, shown.message, Boolean(shown.action));
        if (left !== null && !shown.leaving && !clocks.has(shown.id)) {
            const clock = { left, startedAt: 0 };
            clocks.set(shown.id, clock);
            if (paused.size === 0) start(shown.id, clock);
        }
        return shown;
    });
    visible = items.slice(0, MAX_VISIBLE);
    listeners.forEach((listener) => listener());
}

function replace(id: number, change: Partial<ToastItem>) {
    commit(items.map((item) => (item.id === id ? { ...item, ...change } : item)));
}

const find = (id: number) => items.find((item) => item.id === id && !item.leaving);

/**
 * Raises a toast and returns its id. The same message again adds to the count
 * and starts the reading time over, unless the toast carries an action: two
 * Undo buttons can undo two different things.
 */
export function notify(
    kind: ToastKind,
    message: string,
    options: { action?: ToastAction; lasting?: boolean } = {},
): number {
    const { action, lasting } = options;
    const same =
        kind !== 'loading' && !action
            ? items.find((item) => !item.leaving && !item.action && item.kind === kind && item.message === message)
            : undefined;
    if (same) {
        forgetClock(same.id);
        replace(same.id, {
            count: same.count + 1,
            revision: ++sequence,
            order: same.order === 0 ? 0 : ++sequence,
        });
        return same.id;
    }
    const id = ++sequence;
    commit([...items, { id, kind, message, action, lasting, count: 1, revision: id, order: 0, leaving: false }]);
    return id;
}

/**
 * Turns a toast into another one in place. A visible loading toast is shown
 * for at least 600 ms first, so it never flashes by. If the toast is gone, the
 * result gets a new one.
 */
export function updateToast(
    id: number,
    kind: ToastKind,
    message: string,
    options: { action?: ToastAction } = {},
): number {
    if (id <= clearedUpTo) return id;
    clearTimeout(results.get(id));
    results.delete(id);
    const item = find(id);
    if (!item) return notify(kind, message, options);
    const since = loadingSince.get(id);
    const wait =
        item.kind === 'loading' && kind !== 'loading' && since !== undefined
            ? MIN_LOADING_MS - (performance.now() - since)
            : 0;
    if (wait > 0) {
        results.set(
            id,
            setTimeout(() => updateToast(id, kind, message, options), wait),
        );
        return id;
    }
    forgetClock(id);
    loadingSince.delete(id);
    replace(id, { kind, message, action: options.action, count: 1, revision: ++sequence });
    return id;
}

/** A loading toast that becomes the promise's result. */
export function notifyPromise<T>(
    promise: Promise<T>,
    text: { loading: string; success: string | ((value: T) => string); error: string | ((reason: unknown) => string) },
): number {
    const id = notify('loading', text.loading);
    promise.then(
        (value) => updateToast(id, 'success', typeof text.success === 'function' ? text.success(value) : text.success),
        (reason: unknown) =>
            updateToast(id, 'error', typeof text.error === 'function' ? text.error(reason) : text.error),
    );
    return id;
}

/** Fades a toast out; the next one in the queue takes its place after that. */
export function dismissToast(id: number): void {
    if (!find(id)) return;
    forgetClock(id);
    loadingSince.delete(id);
    if (items.findIndex((item) => item.id === id) >= MAX_VISIBLE) {
        commit(items.filter((item) => item.id !== id));
        return;
    }
    replace(id, { leaving: true });
    setTimeout(() => {
        if (items.some((item) => item.id === id)) commit(items.filter((item) => item.id !== id));
    }, LEAVE_MS);
}

/** Drops every toast, and the results still on their way: they belong to the workspace the user left. */
export function clearToasts(): void {
    clearedUpTo = sequence;
    flashTarget = null;
    [...clocks.keys()].forEach(forgetClock);
    results.forEach((timer) => clearTimeout(timer));
    results.clear();
    loadingSince.clear();
    commit([]);
}

/** Stops every visible toast's time while the user reads, or looks away. */
export function pauseToasts(reason: PauseReason): void {
    if (paused.size === 0) clocks.forEach(stop);
    paused.add(reason);
}

export function resumeToasts(reason: PauseReason): void {
    if (!paused.delete(reason) || paused.size > 0) return;
    clocks.forEach((clock, id) => {
        clock.left = Math.max(MIN_AFTER_PAUSE_MS, clock.left);
        start(id, clock);
    });
}

// ------------------------------------------------------------------ server messages

interface FlashTarget {
    id: number;
    action?: ToastAction;
}

let flashTarget: FlashTarget | null = null;
const raised = new WeakSet<object>();

/** Raises the server's flash messages, once per response. */
export function notifyFlash(flash: object | null | undefined): void {
    if (!flash || raised.has(flash)) return;
    raised.add(flash);
    const { success, started, info, error } = flash as Record<string, unknown>;
    const target = flashTarget;
    for (const [kind, message] of [
        ['success', success],
        ['started', started],
        ['info', info],
        ['error', error],
    ] as const) {
        if (typeof message !== 'string' || message === '') continue;
        if (target && flashTarget === target) {
            flashTarget = null;
            updateToast(target.id, kind, message, { action: kind === 'error' ? undefined : target.action });
        } else {
            notify(kind, message);
        }
    }
}

/**
 * Callbacks for an Inertia visit that reports in one toast: loading first, then
 * the server's flash message or first validation error.
 */
export function visitToast({
    id,
    loading,
    failed,
    action,
}: {
    /** The toast to turn into the loading one, e.g. the one whose Undo was pressed. */
    id?: number;
    loading: string;
    /** For an error without a message. */
    failed: string;
    /** Offered with the server's success message, e.g. Undo. */
    action?: ToastAction;
}) {
    let toast = 0;
    let settled = false;
    return {
        onStart: () => {
            toast = id === undefined ? notify('loading', loading) : updateToast(id, 'loading', loading);
            flashTarget = { id: toast, action };
        },
        onError: (errors: Record<string, string>) => {
            settled = true;
            updateToast(toast, 'error', Object.values(errors)[0] ?? failed);
        },
        onFinish: () => {
            const waiting = flashTarget?.id === toast;
            if (waiting) flashTarget = null;
            // No message came back: the visit was cancelled, or panelConnection.ts already says why.
            if (waiting && !settled) dismissToast(toast);
        },
    };
}
