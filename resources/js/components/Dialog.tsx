import { useEffect, useId, useRef, type ReactNode } from 'react';

import { cn } from '@/lib/cn';
import { trapTab } from '@/lib/focus';
import { Icon, type IconSource } from './Icon';

interface DialogProps {
    open: boolean;
    /** Called on Escape, a click on the backdrop, or a close button. */
    onClose: () => void;
    title: ReactNode;
    description?: ReactNode;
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
export function Dialog({ open, onClose, title, description, icon, children, locked = false, className }: DialogProps) {
    const ref = useRef<HTMLDialogElement>(null);
    const returnTo = useRef<HTMLElement | null>(null);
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
            dialog.querySelector<HTMLElement>('[data-autofocus]')?.focus();
        } else if (!open && dialog.open) {
            dialog.close();
            returnTo.current?.focus();
        }
    }, [open]);

    return (
        <dialog
            ref={ref}
            aria-labelledby={titleId}
            aria-describedby={description ? descriptionId : undefined}
            onCancel={(event) => {
                event.preventDefault();
                if (!locked) {
                    onClose();
                }
            }}
            onKeyDown={(event) => trapTab(event, ref.current)}
            onClick={(event) => {
                if (event.target === event.currentTarget && !locked) {
                    onClose();
                }
            }}
            className={cn(
                'ui-dialog m-auto w-[min(448px,calc(100vw-2rem))] rounded-xl border-0 bg-overlay p-0 text-fg shadow-overlay',
                className,
            )}
        >
            {open && (
                <div className="flex flex-col gap-4 p-4 sm:p-5">
                    <div className="flex items-start gap-3">
                        {icon && (
                            <span className="grid size-8 shrink-0 place-items-center rounded-md border border-line bg-subtle text-fg-muted">
                                <Icon name={icon} size={16} />
                            </span>
                        )}
                        <div className="flex min-w-0 flex-col gap-1 pt-1">
                            <h2
                                id={titleId}
                                className="text-base leading-snug font-semibold text-balance [overflow-wrap:anywhere]"
                            >
                                {title}
                            </h2>
                            {description && (
                                <div id={descriptionId} className="text-sm leading-relaxed text-pretty text-fg-muted">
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
