import {
    createContext,
    use,
    useCallback,
    useEffect,
    useId,
    useLayoutEffect,
    useRef,
    useSyncExternalStore,
    type ReactNode,
} from 'react';

import { useSurface } from '@/hooks/useSurface';
import { cn } from '@/lib/cn';
import { enterDialog, isNextStep, leaveDialog, subscribeDialogs } from '@/lib/dialogStack';
import type { GuideName } from '@/lib/guides';
import { returnFocus, trapTab } from '@/lib/focus';
import { shownDown } from '@/lib/motion';
import { GuideLink } from './GuideLink';
import type { IconSource } from './Icon';
import { ArrowLeft, X } from './icons';

interface DialogProps {
    open: boolean;
    /** Called on Escape, a click on the backdrop, or a close button. */
    onClose: () => void;
    title: ReactNode;
    description?: ReactNode;
    /** For a choice that is hard to undo. */
    guide?: GuideName | false;
    /** Accepted for older call sites; dialogs carry no picture. */
    icon?: IconSource;
    children?: ReactNode;
    /** While true, Escape and the backdrop do nothing (a request is running). */
    locked?: boolean;
    /**
     * Shows a close button in the corner, for a dialog without a Cancel button. In the next step of another
     * dialog it is a Back button before the title.
     */
    closeButton?: boolean;
    /** 440 px for a question, 560 for a form or a list, 840 for two columns. There is no fourth width. */
    size?: keyof typeof widths;
    className?: string;
}

const widths = {
    md: 'w-[min(440px,calc(100vw-2rem))]',
    lg: 'w-[min(560px,calc(100vw-2rem))]',
    xl: 'w-[min(840px,calc(100vw-2rem))]',
} as const;

const NextStep = createContext(false);

/** Inside a dialog: whether it opened from another one, and closing it goes back there. */
export const useNextStep = () => use(NextStep);

/** Whether something between the finger and the sheet is scrolled down. A pull scrolls that first. */
function scrolled(from: Element, sheet: Element): boolean {
    for (let at: Element | null = from; at && at !== sheet; at = at.parentElement) if (at.scrollTop > 0) return true;
    return sheet.scrollTop > 0;
}

/** The sheet moves by itself again, from where the finger left it. */
function letGo(sheet: HTMLElement): void {
    sheet.classList.remove('is-dragging');
    sheet.style.transform = '';
}

/**
 * A modal on the native <dialog> element. showModal() makes the rest of the
 * page inert, so focus stays inside; Escape closes it; focus goes back to
 * whatever opened it, or near it when that is gone. The first element marked data-autofocus gets focus.
 *
 * Two dialogs are never on top of each other: one that opens from another takes its place (dialogStack.ts).
 */
export function Dialog({
    open,
    onClose,
    title,
    description,
    guide,
    children,
    locked = false,
    closeButton = false,
    size = 'md',
    className,
}: DialogProps) {
    const ref = useRef<HTMLDialogElement>(null);
    const returnTo = useRef<HTMLElement | null>(null);
    /** `from` is where the sheet was when the finger took it, which can be halfway through opening. */
    const swipe = useRef<{
        x: number;
        y: number;
        at: number;
        from: number;
        dy: number;
        dragging: boolean;
    } | null>(null);
    const heading = useRef<HTMLHeadingElement>(null);
    const titleId = useId();
    const descriptionId = useId();
    const next = useSyncExternalStore(
        subscribeDialogs,
        useCallback(() => isNextStep(ref.current), []),
        () => false,
    );

    // Before any other dialog opens in the same step, which then remembers the place that got focus back.
    useLayoutEffect(() => {
        const dialog = ref.current;
        if (open || !dialog?.open) return;
        leaveDialog(dialog);
        // It can close under the finger, whose touchend is lost when what it touched is gone.
        swipe.current = null;
        letGo(dialog);
        dialog.close();
        returnFocus(returnTo.current);
    }, [open]);

    useEffect(() => {
        const dialog = ref.current;
        if (!dialog) {
            return;
        }
        if (open && !dialog.open) {
            returnTo.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
            enterDialog(dialog);
            dialog.showModal();
            dialog.scrollTop = 0;
            // Without a field to begin with, the browser would mark the close button.
            const first =
                dialog.querySelector<HTMLElement>('[data-autofocus]') ?? (closeButton ? heading.current : null);
            first?.focus({ preventScroll: true });
        }
    }, [open, closeButton]);

    // A dialog that is removed while open never closes, so the browser does not give focus back.
    const wasOpen = useRef(open);
    wasOpen.current = open;
    useEffect(() => {
        const dialog = ref.current;
        return () => {
            if (dialog) leaveDialog(dialog);
            if (wasOpen.current) returnFocus(returnTo.current);
        };
    }, []);

    // After the effects above: the native dialog closes and gives focus back first, then this lets it leave.
    const content = useSurface(
        ref,
        open && (
            <div className="flex flex-col gap-4 p-4 sm:p-5">
                <div aria-hidden="true" className="-mx-4 -mt-4 -mb-3 grid h-6 touch-none place-items-center lg:hidden">
                    <span className="h-1 w-9 rounded-full bg-line-strong" />
                </div>
                <div className="flex items-start gap-3">
                    {closeButton && next && (
                        <button
                            type="button"
                            aria-label="Back"
                            disabled={locked}
                            onClick={onClose}
                            className="ui-press grid size-9 shrink-0 place-items-center rounded-md border border-line-strong bg-control text-fg-2 hover:bg-hover hover:text-fg disabled:opacity-45 pointer-coarse:size-10"
                        >
                            <ArrowLeft size={16} aria-hidden="true" />
                        </button>
                    )}
                    <div className="flex min-w-0 flex-1 flex-col gap-1">
                        <h2
                            ref={heading}
                            id={titleId}
                            tabIndex={closeButton ? -1 : undefined}
                            className="outline-none text-answer text-balance [overflow-wrap:anywhere]"
                        >
                            {title}
                        </h2>
                        {description && (
                            <div
                                id={descriptionId}
                                className="text-[12.5px] leading-relaxed text-pretty [overflow-wrap:anywhere] text-fg-muted"
                            >
                                {description}
                            </div>
                        )}
                        {guide && <GuideLink to={guide} />}
                    </div>
                    {closeButton && !next && (
                        <button
                            type="button"
                            aria-label="Close"
                            disabled={locked}
                            onClick={onClose}
                            className="ui-press -mt-1 -mr-1 ml-auto grid size-7 shrink-0 place-items-center rounded-md text-fg-muted hover:bg-hover hover:text-fg disabled:opacity-45 pointer-coarse:-mt-2 pointer-coarse:-mr-2 pointer-coarse:size-10"
                        >
                            <X size={16} aria-hidden="true" />
                        </button>
                    )}
                </div>
                {children}
            </div>
        ),
    );

    return (
        <dialog
            ref={ref}
            aria-labelledby={titleId}
            aria-describedby={description ? descriptionId : undefined}
            onCancel={(event) => {
                if (event.target !== event.currentTarget) return;
                event.preventDefault();
                if (!locked) {
                    onClose();
                }
            }}
            onKeyDown={(event) => {
                if (event.target instanceof Element && event.target.closest('dialog') === ref.current)
                    trapTab(event, ref.current);
            }}
            onTouchStart={(event) => {
                if (event.target instanceof Element && event.target.closest('dialog') !== ref.current) return;
                const touch = event.touches[0];
                swipe.current =
                    event.touches.length === 1 &&
                    !(event.target instanceof Element && scrolled(event.target, event.currentTarget)) &&
                    !locked &&
                    window.matchMedia('(width < 1024px)').matches
                        ? { x: touch.clientX, y: touch.clientY, at: event.timeStamp, from: 0, dy: 0, dragging: false }
                        : null;
            }}
            onTouchMove={(event) => {
                const start = swipe.current;
                // A second finger never takes over the drag.
                if (!start || event.touches.length > 1) return;
                const touch = event.touches[0];
                const dx = touch.clientX - start.x;
                const dy = touch.clientY - start.y;
                if (!start.dragging) {
                    // Only a downward pull from the top drags; anything else scrolls.
                    if (dy <= 4 || Math.abs(dx) > dy) {
                        if (Math.abs(dy) > 4 || Math.abs(dx) > 4) swipe.current = null;
                        return;
                    }
                    start.dragging = true;
                    start.from = shownDown(event.currentTarget);
                    event.currentTarget.classList.add('is-dragging');
                }
                start.dy = dy;
                // Past the top it moves less the further it goes (friction, not a wall).
                const pulled = start.from + dy;
                const offset = pulled >= 0 ? pulled : -Math.sqrt(-pulled) * 2;
                event.currentTarget.style.transform = `translateY(${offset}px)`;
            }}
            onTouchEnd={(event) => {
                const start = swipe.current;
                swipe.current = null;
                if (!start?.dragging) return;
                const sheet = event.currentTarget;
                letGo(sheet);
                // A quick flick is enough; a slow pull must pass a quarter of the sheet.
                const velocity = start.dy / Math.max(1, event.timeStamp - start.at);
                if (!locked && (start.dy > sheet.offsetHeight * 0.25 || (start.dy > 12 && velocity > 0.11))) onClose();
            }}
            onTouchCancel={(event) => {
                swipe.current = null;
                letGo(event.currentTarget);
            }}
            onClick={(event) => {
                if (event.target === event.currentTarget && !locked) {
                    onClose();
                }
            }}
            className={cn(
                'ui-dialog mobile-sheet m-auto rounded-lg border border-line-strong bg-overlay p-0 text-fg shadow-[0_24px_60px_-12px_var(--s-shadow-strong)]',
                widths[size],
                className,
            )}
        >
            <NextStep value={next}>{content}</NextStep>
        </dialog>
    );
}
