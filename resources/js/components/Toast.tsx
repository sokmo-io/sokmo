import { Tip } from '@/components/Tip';
import { usePage } from '@inertiajs/react';
import { useCallback, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from 'react';

import { useFlash } from '@/hooks/useFlash';
import { cn } from '@/lib/cn';

import { Alert, Check, X } from '@/components/icons';

export type ToastKind = 'success' | 'error';

interface ToastItem {
    id: number;
    kind: ToastKind;
    message: string;
}

const SUCCESS_MS = 6000;
/** How long a toast takes to leave (the stylesheet's --dur-exit). */
const LEAVE_MS = 140;
const MAX_TOASTS = 3;

/*
 * A tiny store, so any component can raise a toast without a provider:
 * notify('error', 'Couldn’t reach the clipboard.').
 */
let toasts: ToastItem[] = [];
let nextId = 1;
const listeners = new Set<() => void>();

function emit(): void {
    listeners.forEach((listener) => listener());
}

export function notify(kind: ToastKind, message: string): void {
    // The same message twice in a row (a poll, a double click) shows once.
    if (toasts.some((toast) => toast.kind === kind && toast.message === message)) {
        return;
    }
    toasts = [...toasts, { id: nextId++, kind, message }].slice(-MAX_TOASTS);
    emit();
}

export function clearToasts() {
    toasts = [];
    emit();
}

function dismiss(id: number): void {
    toasts = toasts.filter((toast) => toast.id !== id);
    emit();
}

function subscribe(listener: () => void): () => void {
    listeners.add(listener);
    return () => listeners.delete(listener);
}

const getToasts = () => toasts;
const noToasts: ToastItem[] = [];

/** True while the tab is in the background, so success toasts wait for the user. */
function useDocumentHidden(): boolean {
    return useSyncExternalStore(
        (onChange) => {
            document.addEventListener('visibilitychange', onChange);
            return () => document.removeEventListener('visibilitychange', onChange);
        },
        () => document.hidden,
        () => false,
    );
}

interface ToastProps {
    kind: ToastKind;
    message: string;
    onDismiss: () => void;
}

/**
 * One toast with a status icon. Success toasts leave after six seconds
 * (paused while hovered, focused or the tab is hidden); error toasts stay
 * until dismissed. Screen readers hear them through the viewport's live
 * regions, not from this element.
 */
export function Toast({ kind, message, onDismiss }: ToastProps) {
    const [paused, setPaused] = useState(false);
    const [leaving, setLeaving] = useState(false);
    const hidden = useDocumentHidden();
    const success = kind === 'success';

    // Fade out over 140 ms, then leave the stack.
    const leave = useCallback(() => setLeaving(true), []);
    useEffect(() => {
        if (!leaving) {
            return;
        }
        const timer = window.setTimeout(onDismiss, LEAVE_MS);
        return () => window.clearTimeout(timer);
    }, [leaving, onDismiss]);

    useEffect(() => {
        if (!success || paused || hidden || leaving) {
            return;
        }
        const timer = window.setTimeout(leave, SUCCESS_MS);
        return () => window.clearTimeout(timer);
    }, [success, paused, hidden, leaving, leave]);

    return (
        <li
            onMouseEnter={() => setPaused(true)}
            onMouseLeave={() => setPaused(false)}
            onFocus={() => setPaused(true)}
            onBlur={() => setPaused(false)}
            data-leaving={leaving ? '' : undefined}
            className={cn(
                'ui-toast pointer-events-auto flex w-full items-start gap-3 rounded-lg border bg-overlay py-2.5 pr-2 pl-2.5 text-fg shadow-[0_12px_32px_-8px_var(--s-shadow-strong)]',
                success ? 'border-line-strong' : 'border-danger-line',
            )}
        >
            <span
                aria-hidden="true"
                className={cn(
                    'grid size-7 shrink-0 place-items-center rounded-md',
                    success ? 'bg-success-muted text-success-fg' : 'bg-danger-muted text-danger-fg',
                )}
            >
                {success ? <Check size={14} /> : <Alert size={14} />}
            </span>
            <p className="flex min-w-0 flex-auto flex-col gap-0.5 pt-px">
                <span className={cn('lbl', success ? 'text-success-fg' : 'text-danger-fg')}>
                    {success ? 'Done' : 'Something went wrong'}
                </span>
                <span className="text-[12.5px] leading-snug text-fg [overflow-wrap:anywhere]">{message}</span>
            </p>
            <Tip text="Dismiss">
                <button
                    type="button"
                    onClick={leave}
                    aria-label="Dismiss"
                    className="touch-label ui-press grid size-7 shrink-0 place-items-center rounded-md text-fg-2 hover:bg-hover hover:text-fg pointer-coarse:size-10"
                >
                    <X size={14} aria-hidden="true" />
                    <span className="touch-only">Dismiss</span>
                </button>
            </Tip>
        </li>
    );
}

/** The control the user last pressed or focused, so a toast can keep clear of it. */
let lastTarget: Element | null = null;

function remember(event: Event): void {
    if (event.target instanceof Element) {
        lastTarget = event.target;
    }
}

function overlaps(a: DOMRect, b: DOMRect): boolean {
    return a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
}

/**
 * The controls a toast must not cover: the one the user just used and the
 * rest of its form (a Save button next to the field that kept focus).
 */
function busyRects(): DOMRect[] {
    const anchor = (
        document.activeElement && document.activeElement !== document.body ? document.activeElement : lastTarget
    ) as Element | null;
    if (!anchor || !anchor.isConnected) {
        return [];
    }
    const form = anchor.closest('form');
    const controls = form ? [...form.querySelectorAll('button, input, select, textarea, a[href]')] : [];
    return [anchor, ...controls].map((element) => element.getBoundingClientRect()).filter((rect) => rect.width > 0);
}

/**
 * Shows the page's flash messages and notify() calls as toasts, bottom
 * right. Two live regions that are always in the DOM announce them: polite
 * for success, assertive for errors.
 */
export function ToastViewport() {
    const page = usePage();
    const flash = useFlash();
    const items = useSyncExternalStore(subscribe, getToasts, () => noToasts);
    const lastPage = useRef<unknown>(null);
    const [spoken, setSpoken] = useState<{ success: string; error: string }>({
        success: '',
        error: '',
    });
    const lastSpoken = useRef(0);
    const list = useRef<HTMLOListElement>(null);
    // Bottom right by default; the top when the stack would cover what the user just pressed.
    const [top, setTop] = useState(false);

    useEffect(() => {
        document.addEventListener('pointerdown', remember, true);
        document.addEventListener('focusin', remember, true);
        return () => {
            document.removeEventListener('pointerdown', remember, true);
            document.removeEventListener('focusin', remember, true);
        };
    }, []);

    useLayoutEffect(() => {
        if (items.length === 0) {
            setTop(false);
            return;
        }
        if (top || !list.current) {
            return;
        }
        const stack = list.current.getBoundingClientRect();
        if (busyRects().some((rect) => overlaps(rect, stack))) {
            setTop(true);
        }
    }, [items, top]);

    useEffect(() => {
        if (lastPage.current === page) {
            return;
        }
        lastPage.current = page;
        if (flash.success) {
            notify('success', flash.success);
        }
        if (flash.error) {
            notify('error', flash.error);
        }
    }, [page, flash.success, flash.error]);

    useEffect(() => {
        const fresh = items.filter((item) => item.id > lastSpoken.current);
        if (fresh.length === 0) {
            return;
        }
        lastSpoken.current = fresh[fresh.length - 1].id;
        const said = (kind: ToastKind) =>
            fresh
                .filter((item) => item.kind === kind)
                .map((item) => item.message)
                .join(' ');
        setSpoken({ success: said('success'), error: said('error') });
    }, [items]);

    const close = useCallback((id: number) => dismiss(id), []);

    return (
        <section aria-label="Notifications">
            <p aria-live="polite" aria-atomic="true" className="sr-only">
                {spoken.success}
            </p>
            <p aria-live="assertive" aria-atomic="true" className="sr-only">
                {spoken.error}
            </p>
            <ol
                ref={list}
                data-edge={top ? 'top' : 'bottom'}
                className={cn(
                    'pointer-events-none fixed right-4 left-4 z-50 flex flex-col items-end gap-2 sm:left-auto sm:w-[380px]',
                    top ? 'top-4 max-lg:top-[var(--header-height)]' : 'bottom-4 max-lg:bottom-[var(--page-bottom)]',
                )}
            >
                {items.map((toast) => (
                    <ToastSlot key={toast.id} toast={toast} onDismiss={close} />
                ))}
            </ol>
        </section>
    );
}

function ToastSlot({ toast, onDismiss }: { toast: ToastItem; onDismiss: (id: number) => void }) {
    const dismissThis = useCallback(() => onDismiss(toast.id), [onDismiss, toast.id]);
    return <Toast kind={toast.kind} message={toast.message} onDismiss={dismissThis} />;
}
