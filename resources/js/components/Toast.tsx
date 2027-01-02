import { tile } from '@/components/Tile';
import { router, usePage } from '@inertiajs/react';
import {
    useEffect,
    useLayoutEffect,
    useRef,
    useState,
    useSyncExternalStore,
    type CSSProperties,
    type PointerEvent as ReactPointerEvent,
} from 'react';
import { createPortal } from 'react-dom';

import { useHotkey } from '@/hooks/useHotkeys';
import { useRestingDialog } from '@/hooks/useRestingDialog';
import { cn } from '@/lib/cn';
import { shownRight } from '@/lib/motion';
import {
    dismissToast,
    getToasts,
    notifyFlash,
    pauseToasts,
    resumeToasts,
    subscribeToasts,
    type PauseReason,
    type ToastItem,
    type ToastKind,
} from '@/lib/toasts';

import { Button } from './Button';
import { Icon } from './Icon';
import { Alert, Check, Info, Play, X } from './icons';
import { Spinner } from './Spinner';
import { Tip } from './Tip';

export { clearToasts, notify, notifyPromise, updateToast, visitToast } from '@/lib/toasts';

const looks: Record<ToastKind, { title: string; icon?: typeof Check; border: string; mark: string; text: string }> = {
    success: {
        title: 'Done',
        icon: Check,
        border: 'border-line-strong',
        mark: 'bg-success-muted text-success-fg',
        text: 'text-success-fg',
    },
    // Queued work: the message says where to see it end.
    started: {
        title: 'Started',
        icon: Play,
        border: 'border-line-strong',
        mark: 'bg-info-muted text-info-fg',
        text: 'text-info-fg',
    },
    info: {
        title: 'Note',
        icon: Info,
        border: 'border-line-strong',
        mark: 'bg-info-muted text-info-fg',
        text: 'text-info-fg',
    },
    warning: {
        title: 'Check this',
        icon: Alert,
        border: 'border-attention-line',
        mark: 'bg-attention-muted text-attention-fg',
        text: 'text-attention-fg',
    },
    error: {
        title: 'Something went wrong',
        icon: Alert,
        border: 'border-danger-line',
        mark: 'bg-danger-muted text-danger-fg',
        text: 'text-danger-fg',
    },
    loading: {
        title: 'Working',
        border: 'border-line-strong',
        mark: 'bg-subtle text-fg-muted',
        text: 'text-fg-muted',
    },
};

/** How far each older toast sits behind the one in front of it. */
const STEP = 14;
const SHRINK = 0.05;
/** Between toasts while the stack is open. */
const GAP = 8;
const SWIPE_START = 8;
const SWIPE_AWAY = 72;

interface ToastProps {
    toast: ToastItem;
    /** 0 is in front. */
    depth: number;
    open: boolean;
    style: CSSProperties;
    onLeave: (id: number) => void;
    onSize: (id: number, height: number) => void;
}

function Toast({ toast, depth, open, style, onLeave, onSize }: ToastProps) {
    const { id, kind, message, action, count, leaving } = toast;
    const look = looks[kind];
    const body = useRef<HTMLDivElement>(null);
    const dismiss = useRef<HTMLButtonElement>(null);
    /** `from` is where the toast was when the finger took it: it can still be on its way back. */
    const swipe = useRef<{
        pointer: number;
        x: number;
        y: number;
        at: number;
        from: number;
        dx: number;
        active: boolean;
    } | null>(null);

    useLayoutEffect(() => {
        const node = body.current;
        if (!node) return;
        const measure = () => onSize(id, node.offsetHeight);
        measure();
        const observer = new ResizeObserver(measure);
        observer.observe(node);
        return () => observer.disconnect();
    }, [id, onSize]);

    function release(event: ReactPointerEvent<HTMLLIElement>, cancelled: boolean) {
        const start = swipe.current;
        if (!start || start.pointer !== event.pointerId) return;
        swipe.current = null;
        if (!start.active) return;
        const node = event.currentTarget;
        node.removeAttribute('data-swiping');
        node.style.opacity = '';
        // A quick flick is enough; a slow pull must pass the threshold.
        const velocity = Math.abs(start.dx) / Math.max(1, event.timeStamp - start.at);
        if (cancelled || (Math.abs(start.dx) < SWIPE_AWAY && velocity < 0.11)) {
            node.style.translate = '';
            return;
        }
        if (!window.matchMedia('(prefers-reduced-motion: reduce)').matches) {
            node.style.translate = `${start.dx > 0 ? 110 : -110}%`;
        }
        node.setAttribute('data-swiped', '');
        onLeave(id);
    }

    return (
        <li
            data-toast={id}
            data-leaving={leaving ? '' : undefined}
            data-covered={depth > 0 && !open ? '' : undefined}
            style={style}
            onPointerDown={(event) => {
                if (event.pointerType !== 'touch' || !event.isPrimary || leaving) return;
                const { pointerId: pointer, clientX: x, clientY: y, timeStamp: at } = event;
                swipe.current = { pointer, x, y, at, from: 0, dx: 0, active: false };
            }}
            onPointerMove={(event) => {
                const start = swipe.current;
                if (!start || start.pointer !== event.pointerId) return;
                const dx = event.clientX - start.x;
                if (!start.active) {
                    if (Math.abs(dx) < SWIPE_START || Math.abs(dx) < Math.abs(event.clientY - start.y)) return;
                    start.active = true;
                    start.from = shownRight(event.currentTarget);
                    event.currentTarget.setPointerCapture(event.pointerId);
                    event.currentTarget.setAttribute('data-swiping', '');
                }
                start.dx = dx;
                const pulled = start.from + dx;
                event.currentTarget.style.translate = `${pulled}px`;
                event.currentTarget.style.opacity = String(
                    1 - Math.min(0.6, Math.abs(pulled) / event.currentTarget.offsetWidth),
                );
            }}
            onPointerUp={(event) => release(event, false)}
            onPointerCancel={(event) => release(event, true)}
            className={cn(
                'ui-toast pointer-events-auto absolute inset-x-0 overflow-hidden rounded-lg border bg-overlay text-fg shadow-[0_12px_32px_-8px_var(--s-shadow-strong)]',
                look.border,
            )}
        >
            <div ref={body} className="ui-toast-body flex items-start gap-3 py-2.5 pr-2 pl-2.5">
                <span aria-hidden="true" className={cn(tile.sm, look.mark)}>
                    <span key={kind} className="ui-toast-new grid">
                        {look.icon ? <Icon name={look.icon} size={16} /> : <Spinner size={14} />}
                    </span>
                </span>
                <p key={`${kind}:${message}`} className="ui-toast-new flex min-w-0 flex-auto flex-col gap-0.5 pt-px">
                    <span className={cn('lbl flex items-center gap-1.5', look.text)}>
                        {look.title}
                        {count > 1 && (
                            <span key={count} className="ui-toast-new nums tracking-normal normal-case">
                                <span aria-hidden="true">×{count}</span>
                                <span className="sr-only">{count} times</span>
                            </span>
                        )}
                    </span>
                    <span className="text-[12.5px] leading-snug text-fg [overflow-wrap:anywhere]">{message}</span>
                </p>
                <span className="flex shrink-0 items-center gap-1">
                    {action && (
                        <Button
                            size="sm"
                            variant="default"
                            onClick={(event) => {
                                // The button goes away with its toast's old message; keep the keyboard in the toast.
                                if (document.activeElement === event.currentTarget) dismiss.current?.focus();
                                action.onSelect(id);
                            }}
                        >
                            {action.label}
                        </Button>
                    )}
                    <Tip text="Dismiss">
                        <button
                            ref={dismiss}
                            type="button"
                            onClick={() => onLeave(id)}
                            aria-label="Dismiss"
                            className="touch-label ui-press grid size-7 shrink-0 place-items-center rounded-md text-fg-2 hover:bg-hover hover:text-fg pointer-coarse:size-10"
                        >
                            <X size={14} aria-hidden="true" />
                            <span className="touch-only">Dismiss</span>
                        </button>
                    </Tip>
                </span>
            </div>
        </li>
    );
}

/** The control the user last pressed or focused, so a toast can keep clear of it. */
let lastTarget: Element | null = null;

const inToasts = (element: Element | null) => Boolean(element?.closest('.ui-toasts'));

function remember(event: Event): void {
    if (event.target instanceof Element && !inToasts(event.target)) {
        lastTarget = event.target;
    }
}

function overlaps(a: DOMRect, b: DOMRect): boolean {
    return a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
}

/**
 * The controls a toast must not cover: the one the user just used and the
 * rest of its form (a Save button next to the field that kept focus), or
 * all of the dialog that the toast is in.
 */
function busyRects(dialog: HTMLElement | null): DOMRect[] {
    const controlsOf = (place: Element) =>
        [...place.querySelectorAll('button, input, select, textarea, a[href]')].filter((one) => !inToasts(one));
    const shown = (elements: Element[]) =>
        elements.map((element) => element.getBoundingClientRect()).filter((rect) => rect.width > 0);
    if (dialog) return shown(controlsOf(dialog));
    const active = document.activeElement;
    const anchor = active && active !== document.body && !inToasts(active) ? active : lastTarget;
    if (!anchor || !anchor.isConnected) {
        return [];
    }
    const form = anchor.closest('form');
    return shown([anchor, ...(form ? controlsOf(form) : [])]);
}

/** What the live regions say: one for news, one that interrupts for errors. */
function useSpoken(items: ToastItem[]) {
    const [spoken, setSpoken] = useState({ status: '', alert: '' });
    const heard = useRef(new Map<number, number>());

    useEffect(() => {
        const fresh = items.filter((item) => !item.leaving && heard.current.get(item.id) !== item.revision);
        heard.current = new Map(items.map((item) => [item.id, item.revision]));
        if (fresh.length === 0) return;
        const say = (errors: boolean) =>
            fresh
                .filter((item) => (item.kind === 'error') === errors)
                .map((item) => (item.count > 1 ? `${item.message} (${item.count} times)` : item.message))
                .join(' ');
        setSpoken({ status: say(false), alert: say(true) });
    }, [items]);

    return spoken;
}

const noToasts: ToastItem[] = [];
const reasons: PauseReason[] = ['hover', 'focus', 'touch', 'hidden'];

/**
 * Shows the server's flash messages and notify() calls as a stack, bottom
 * right: the newest in front, older ones peeking out behind it. Hovering,
 * tapping or tabbing into the stack opens it and stops the clock.
 */
export function ToastViewport({
    flash: showsFlash = true,
}: {
    /** False on a page that shows the server's messages itself. */
    flash?: boolean;
}) {
    const { flash } = usePage();
    const items = useSyncExternalStore(subscribeToasts, getToasts, () => noToasts);
    const spoken = useSpoken(items);
    const resting = useRestingDialog();
    // A message that waits for the person has to be in reach, also while a dialog is open.
    const dialog = items.some((item) => item.lasting) ? resting : null;
    const list = useRef<HTMLOListElement>(null);
    const returnTo = useRef<Element | null>(null);
    const [heights, setHeights] = useState<Record<number, number>>({});
    const [hovered, setHovered] = useState(false);
    const [focused, setFocused] = useState(false);
    const [tapped, setTapped] = useState(false);
    // Bottom right by default; the top when the stack would cover what the user just pressed.
    const [top, setTop] = useState(false);

    const live = items.filter((item) => !item.leaving).sort((a, b) => b.order - a.order);
    const open = hovered || focused || tapped;
    const heightOf = (item: ToastItem) => (heights[item.id] ?? 0) + 2;
    const front = live[0] ?? items[items.length - 1];
    const frontHeight = front && heights[front.id] ? heightOf(front) : undefined;
    const opened = live.reduce((sum, item) => sum + heightOf(item) + GAP, -GAP);
    const stackHeight = open ? Math.max(0, opened) : (frontHeight ?? 0) + STEP * Math.max(0, live.length - 1);

    const [onSize] = useState(() => (id: number, height: number) => {
        setHeights((known) => (known[id] === height ? known : { ...known, [id]: height }));
    });

    useEffect(() => {
        if (showsFlash) notifyFlash(flash);
        const stopFlash = showsFlash && router.on('flash', ({ detail }) => notifyFlash(detail.flash));
        const onVisibility = () => (document.hidden ? pauseToasts : resumeToasts)('hidden');
        onVisibility();
        document.addEventListener('visibilitychange', onVisibility);
        document.addEventListener('pointerdown', remember, true);
        document.addEventListener('focusin', remember, true);
        return () => {
            if (stopFlash) stopFlash();
            document.removeEventListener('visibilitychange', onVisibility);
            document.removeEventListener('pointerdown', remember, true);
            document.removeEventListener('focusin', remember, true);
            reasons.forEach(resumeToasts);
        };
        // The page's own flash is read once; later ones arrive as events.
    }, []);

    useEffect(() => (hovered ? pauseToasts : resumeToasts)('hover'), [hovered]);
    useEffect(() => (focused ? pauseToasts : resumeToasts)('focus'), [focused]);

    // Removing a toast can take the pointer or focus with it without an event.
    useEffect(() => {
        if (items.length === 0) {
            setHovered(false);
            setTapped(false);
            setHeights({});
        }
        if (!list.current?.contains(document.activeElement)) setFocused(false);
    }, [items]);

    // While a finger is down, and after a tap opened the stack until a tap elsewhere.
    useEffect(() => {
        const inside = (event: Event) => event.target instanceof Node && list.current?.contains(event.target);
        const down = (event: PointerEvent) => {
            if (inside(event)) {
                if (event.pointerType === 'touch') pauseToasts('touch');
            } else {
                setTapped(false);
            }
        };
        const up = (event: PointerEvent) => {
            if (event.pointerType === 'touch' && !tapped) resumeToasts('touch');
        };
        document.addEventListener('pointerdown', down, true);
        document.addEventListener('pointerup', up, true);
        document.addEventListener('pointercancel', up, true);
        if (tapped) pauseToasts('touch');
        else resumeToasts('touch');
        return () => {
            document.removeEventListener('pointerdown', down, true);
            document.removeEventListener('pointerup', up, true);
            document.removeEventListener('pointercancel', up, true);
        };
    }, [tapped]);

    // In another place, and back from it, the room is looked for again.
    useLayoutEffect(() => setTop(false), [dialog]);
    useLayoutEffect(() => {
        if (items.length === 0) {
            setTop(false);
            return;
        }
        if (top || !list.current) {
            return;
        }
        const stack = list.current.getBoundingClientRect();
        if (busyRects(dialog).some((rect) => overlaps(rect, stack))) {
            setTop(true);
        }
    }, [items, top, stackHeight, dialog]);

    useHotkey('g n', () => list.current?.querySelector<HTMLElement>(`[data-toast="${front?.id}"] button`)?.focus(), {
        description: 'Message in the corner',
        group: 'General',
    });

    function leave(id: number) {
        const node = list.current?.querySelector(`[data-toast="${id}"]`);
        // Only for the keyboard: a press with the pointer has no place to go back to.
        if (focused && node?.contains(document.activeElement)) {
            const next = live.find((item) => item.id !== id);
            const target = next
                ? list.current?.querySelector<HTMLElement>(`[data-toast="${next.id}"] button[aria-label="Dismiss"]`)
                : returnTo.current;
            if (target instanceof HTMLElement && target.isConnected) target.focus({ preventScroll: true });
        }
        dismissToast(id);
    }

    const away = top ? 1 : -1;
    const messages = (
        <section aria-label="Messages">
            <p role="status" className="sr-only">
                {spoken.status}
            </p>
            <p role="alert" className="sr-only">
                {spoken.alert}
            </p>
            <ol
                ref={list}
                data-edge={top ? 'top' : 'bottom'}
                style={{ height: stackHeight }}
                onPointerEnter={(event) => {
                    if (event.pointerType !== 'touch') setHovered(true);
                }}
                onPointerLeave={(event) => {
                    if (event.pointerType !== 'touch') setHovered(false);
                }}
                onFocus={(event) => {
                    if (!event.currentTarget.contains(event.relatedTarget)) returnTo.current = event.relatedTarget;
                    // A click focuses the button too, but the reader is not in the stack with the keyboard.
                    if (document.documentElement.dataset.input !== 'pointer') setFocused(true);
                }}
                onBlur={(event) => {
                    if (!event.currentTarget.contains(event.relatedTarget)) setFocused(false);
                }}
                onClick={(event) => {
                    const pointer = (event.nativeEvent as globalThis.PointerEvent).pointerType;
                    if (pointer !== 'touch' || (event.target as Element).closest('button')) return;
                    setTapped(!tapped && live.length > 1);
                }}
                className={cn('ui-toasts fixed z-50', open ? 'pointer-events-auto' : 'pointer-events-none')}
            >
                {[...items]
                    .sort((a, b) => a.id - b.id)
                    .map((toast) => {
                        const newer = live.filter((other) => other.order > toast.order);
                        const depth = newer.length;
                        const offset = open
                            ? newer.reduce((sum, other) => sum + heightOf(other) + GAP, 0)
                            : STEP * depth;
                        const style = {
                            '--y': `${away * offset}px`,
                            '--s': open ? 1 : 1 - SHRINK * depth,
                            zIndex: toast.order,
                            // Behind the front one, a longer toast must not stick out at the other side.
                            height: depth > 0 && !open ? frontHeight : undefined,
                        } as CSSProperties;
                        return (
                            <Toast
                                key={toast.id}
                                toast={toast}
                                depth={depth}
                                open={open}
                                style={style}
                                onLeave={leave}
                                onSize={onSize}
                            />
                        );
                    })}
            </ol>
        </section>
    );
    return dialog ? createPortal(messages, dialog) : messages;
}
