import { useEffect, useRef, useState, type ReactNode } from 'react';

import { cn } from '@/lib/cn';
import { ariaKeys, withShortcut } from '@/lib/hotkeys';
import { Check, Copy } from '@/components/icons';

import type { IconSource } from './Icon';

import { Button, type ButtonVariant } from './Button';
import { Dialog } from './Dialog';
import { notify } from './Toast';

interface ConfirmButtonProps {
    /** What the trigger says, e.g. "Roll back". */
    children: ReactNode;
    /** The dialog's question, e.g. "Put the previous release back?" */
    question: string;
    /** What happens, in a sentence or two. */
    description?: ReactNode;
    confirmLabel: string;
    /** The confirm button's label while the request runs, e.g. "Rolling back…". */
    busyLabel?: string;
    onConfirm: () => void;
    icon?: IconSource;
    /** The picture in the dialog; defaults to the trigger's icon. */
    dialogIcon?: IconSource;
    variant?: ButtonVariant;
    /**
     * True while the request runs. The dialog stays open (and locked) until
     * it turns false again, so the result lands where the user is looking.
     * Leave it out and the dialog closes as soon as the user confirms.
     */
    busy?: boolean;
    disabled?: boolean;
    className?: string;
    /** Extra text for screen readers on the trigger, e.g. the token's name. */
    srLabel?: string;
    /** The key that opens it too, shown in the trigger's tooltip ("Roll back · R"). */
    shortcut?: string;
    /** Bump it to open the dialog from elsewhere (a shortcut, a ⌘K action). */
    openSignal?: number;
    /** Replaces the dialog's buttons row width, e.g. a wider preview. */
    dialogClassName?: string;
}

/**
 * A button that asks in a modal dialog before doing something that cannot
 * be undone from here. Cancel has focus first, so Enter never destroys.
 */
export function ConfirmButton({
    children,
    question,
    description,
    confirmLabel,
    busyLabel,
    onConfirm,
    icon,
    dialogIcon,
    variant = 'default',
    busy,
    disabled,
    className,
    srLabel,
    shortcut,
    openSignal,
    dialogClassName,
}: ConfirmButtonProps) {
    const [open, setOpen] = useState(false);

    useEffect(() => {
        if (openSignal && !disabled) {
            setOpen(true);
        }
        // Only a new signal opens it, not a change of `disabled`.
    }, [openSignal]);
    const confirmed = useRef(false);
    const sawBusy = useRef(false);

    useEffect(() => {
        if (!confirmed.current) {
            return;
        }
        if (busy) {
            sawBusy.current = true;
        } else if (sawBusy.current) {
            confirmed.current = false;
            sawBusy.current = false;
            setOpen(false);
        }
    }, [busy]);

    function confirm() {
        onConfirm();
        if (busy === undefined) {
            setOpen(false);
        } else {
            confirmed.current = true;
        }
    }

    return (
        <>
            <Button
                variant={variant}
                icon={icon}
                onClick={() => setOpen(true)}
                loading={Boolean(busy)}
                disabled={disabled}
                className={className}
                aria-haspopup="dialog"
                title={
                    shortcut ? withShortcut(typeof children === 'string' ? children : question, shortcut) : undefined
                }
                aria-keyshortcuts={shortcut ? ariaKeys(shortcut) : undefined}
            >
                {children}
                {srLabel && <span className="sr-only"> {srLabel}</span>}
            </Button>
            <Dialog
                open={open}
                onClose={() => setOpen(false)}
                title={question}
                description={description}
                icon={dialogIcon ?? icon}
                locked={Boolean(busy)}
                className={dialogClassName}
            >
                <div className="flex flex-wrap justify-end gap-2 pt-1">
                    <Button variant="default" onClick={() => setOpen(false)} disabled={Boolean(busy)} data-autofocus>
                        Cancel
                    </Button>
                    <Button
                        variant="danger"
                        onClick={confirm}
                        loading={Boolean(busy)}
                        loadingText={busyLabel ?? `${confirmLabel}…`}
                    >
                        {confirmLabel}
                    </Button>
                </div>
            </Dialog>
        </>
    );
}

interface CopyButtonProps {
    value: string;
    label?: string;
    className?: string;
}

/** Copies a value and says so. */
export function CopyButton({ value, label = 'Copy', className }: CopyButtonProps) {
    const [copied, setCopied] = useState(false);

    useEffect(() => {
        if (!copied) {
            return;
        }
        const timer = window.setTimeout(() => setCopied(false), 2000);
        return () => window.clearTimeout(timer);
    }, [copied]);

    return (
        <button
            type="button"
            onClick={() => {
                if (!navigator.clipboard) {
                    notify('error', 'This browser blocked the clipboard. Select the text and copy it by hand.');
                    return;
                }
                navigator.clipboard.writeText(value).then(
                    () => setCopied(true),
                    () => notify('error', 'Couldn’t reach the clipboard. Select the text and copy it by hand.'),
                );
            }}
            className={cn(
                'inline-flex h-8 shrink-0 items-center gap-1.5 rounded-md border border-line-strong/70 bg-subtle px-2.5 text-[12.5px] font-medium text-fg transition-[background-color,border-color,transform] duration-[120ms] hover:border-line-strong hover:bg-raised active:scale-[.98] light:bg-panel light:hover:bg-subtle pointer-coarse:h-10',
                className,
            )}
        >
            {copied ? (
                <Check size={14} strokeWidth={2} aria-hidden="true" className="shrink-0 text-success-fg" />
            ) : (
                <Copy size={14} strokeWidth={1.75} aria-hidden="true" className="shrink-0 text-fg-muted" />
            )}
            {/* Both labels share one cell so the button never changes width. */}
            <span className="grid">
                <span className={cn('[grid-area:1/1]', copied && 'invisible')}>{label}</span>
                <span aria-hidden="true" className={cn('[grid-area:1/1]', !copied && 'invisible')}>
                    Copied
                </span>
            </span>
            <span role="status" className="sr-only">
                {copied ? 'Copied to the clipboard' : ''}
            </span>
        </button>
    );
}
