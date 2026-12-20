import { useEffect, useId, useRef, type ReactNode } from 'react';

import { cn } from '@/lib/cn';
import { trapTab } from '@/lib/focus';
import type { IconSource } from './Icon';

interface DialogProps {
    open: boolean;
    /** Called on Escape, a click on the backdrop, or a close button. */
    onClose: () => void;
    title: ReactNode;
    description?: ReactNode;
    /** Accepted for older call sites; dialogs carry no picture. */
    icon?: IconSource;
    children?: ReactNode;
    /** While true, Escape and the backdrop do nothing (a request is running). */
    locked?: boolean;
    className?: string;
}

/**
 * A modal on the native <dialog> element. showModal() makes the rest of the
 * page inert, so focus stays inside; Escape closes it; focus goes back to
 * whatever opened it. The first element marked data-autofocus gets focus.
 */
export function Dialog({ open, onClose, title, description, children, locked = false, className }: DialogProps) {
    const ref = useRef<HTMLDialogElement>(null);
    const returnTo = useRef<HTMLElement | null>(null);
    const swipe = useRef<{ x: number; y: number } | null>(null);
    const titleId = useId();
    const descriptionId = useId();

    useEffect(() => {
        const dialog = ref.current;
        if (!dialog) {
            return;
        }
        if (open && !dialog.open) {
            returnTo.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
            dialog.showModal();
            dialog.scrollTop = 0;
            dialog.querySelector<HTMLElement>('[data-autofocus]')?.focus({ preventScroll: true });
        } else if (!open && dialog.open) {
            dialog.close();
            returnTo.current?.focus({ preventScroll: true });
        }
    }, [open]);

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
                    event.currentTarget.scrollTop <= 0 &&
                    !locked &&
                    window.matchMedia('(width < 1024px)').matches
                        ? { x: touch.clientX, y: touch.clientY }
                        : null;
            }}
            onTouchEnd={(event) => {
                const start = swipe.current;
                swipe.current = null;
                const touch = event.changedTouches[0];
                if (!locked && start && touch.clientY - start.y > Math.max(56, Math.abs(touch.clientX - start.x)))
                    onClose();
            }}
            onTouchCancel={() => {
                swipe.current = null;
            }}
            onClick={(event) => {
                if (event.target === event.currentTarget && !locked) {
                    onClose();
                }
            }}
            className={cn(
                'ui-dialog mobile-sheet m-auto w-[min(440px,calc(100vw-2rem))] rounded-lg border border-line-strong bg-overlay p-0 text-fg shadow-[0_24px_60px_-12px_var(--s-shadow-strong)]',
                className,
            )}
        >
            {open && (
                <div className="flex flex-col gap-4 p-4 sm:p-5">
                    <div
                        aria-hidden="true"
                        className="-mx-4 -mt-4 -mb-3 grid h-6 touch-none place-items-center lg:hidden"
                    >
                        <span className="h-1 w-9 rounded-full bg-line-strong" />
                    </div>
                    <div className="flex items-start gap-3">
                        <div className="flex min-w-0 flex-col gap-1">
                            <h2
                                id={titleId}
                                className="text-[14px] leading-5 font-semibold tracking-[-0.01em] text-balance [overflow-wrap:anywhere]"
                            >
                                {title}
                            </h2>
                            {description && (
                                <div
                                    id={descriptionId}
                                    className="text-[12.5px] leading-relaxed text-pretty text-fg-muted"
                                >
                                    {description}
                                </div>
                            )}
                        </div>
                    </div>
                    {children}
                </div>
            )}
        </dialog>
    );
}
