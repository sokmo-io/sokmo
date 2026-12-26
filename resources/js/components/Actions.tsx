import { cancelledQuestions } from '@/lib/confirmIdentity';
import { ActionBar } from '@/components/ActionBar';
import { useEffect, useRef, useState, type HTMLAttributes, type ReactNode } from 'react';

import { cn } from '@/lib/cn';
import { ariaKeys, withShortcut } from '@/lib/hotkeys';
import { Check, Copy } from '@/components/icons';
import { partName } from '@/components/icons/Chips';
import type { DatabaseKind } from '@/types/models';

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
    /** The confirm button's label while the request runs, e.g. "Rolling back". */
    busyLabel?: string;
    onConfirm: () => void;
    /** `primary` for an action that destroys nothing. */
    confirmVariant?: ButtonVariant;
    icon?: IconSource;
    /** The picture in the dialog; defaults to the trigger's icon. */
    dialogIcon?: IconSource;
    variant?: ButtonVariant;
    /** The trigger's size; the dialog's buttons keep theirs. */
    size?: 'sm' | 'md';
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
    /** Runs at once, without the dialog: for a change that offers Undo in its toast. */
    immediate?: boolean;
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
    confirmVariant = 'destructive',
    icon,
    dialogIcon,
    variant = 'default',
    size,
    busy,
    disabled,
    className,
    srLabel,
    shortcut,
    immediate = false,
    dialogClassName,
}: ConfirmButtonProps) {
    const [open, setOpen] = useState(false);
    const confirmed = useRef(false);
    const sawBusy = useRef(false);
    const cancelled = useRef(0);

    useEffect(() => {
        if (!confirmed.current) {
            return;
        }
        if (busy) {
            sawBusy.current = true;
        } else if (sawBusy.current) {
            confirmed.current = false;
            sawBusy.current = false;
            // Back from "Confirm it's you" returns to this question.
            if (cancelled.current === cancelledQuestions()) setOpen(false);
        }
    }, [busy]);

    function confirm() {
        cancelled.current = cancelledQuestions();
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
                size={size}
                icon={icon}
                onClick={() => (immediate ? onConfirm() : setOpen(true))}
                loading={Boolean(busy)}
                disabled={disabled}
                className={className}
                aria-haspopup={immediate ? undefined : 'dialog'}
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
                <ActionBar cancel={() => setOpen(false)} busy={Boolean(busy)} focusCancel>
                    <Button
                        variant={confirmVariant}
                        onClick={confirm}
                        loading={Boolean(busy)}
                        loadingText={busyLabel ?? confirmLabel}
                    >
                        {confirmLabel}
                    </Button>
                </ActionBar>
            </Dialog>
        </>
    );
}

export function RestartDatabaseButton({
    kind = 'postgresql',
    serverName,
    retry,
    busy,
    onConfirm,
}: {
    kind?: DatabaseKind;
    serverName: string;
    retry?: boolean;
    busy: boolean;
    onConfirm: () => void;
}) {
    const name = partName(kind);
    const label = retry ? `Restart ${name} and retry` : `Restart ${name}`;
    return (
        <ConfirmButton
            question={`Restart ${name} on ${serverName}?`}
            description={`All sites using this database server will lose their connections for a few seconds. This interrupts active transactions.${retry ? ' Sokmo will retry setup after the restart.' : ''}`}
            confirmLabel={label}
            busyLabel="Restarting"
            busy={busy}
            variant={retry ? 'primary' : 'default'}
            onConfirm={onConfirm}
        >
            {label}
        </ConfirmButton>
    );
}

interface CopyButtonProps extends Omit<HTMLAttributes<HTMLButtonElement>, 'onClick' | 'children'> {
    value: string;
    label?: string;
    variant?: ButtonVariant;
    size?: 'sm' | 'md';
    /** For a value that stands nowhere on the page: shows it when the browser does not let Sokmo copy. */
    onRefused?: () => void;
}

/** Copies a value and says so. */
export function CopyButton({
    value,
    label = 'Copy',
    variant = 'default',
    size,
    onRefused,
    className,
    ...props
}: CopyButtonProps) {
    const [copied, setCopied] = useState(false);

    useEffect(() => {
        if (!copied) {
            return;
        }
        const timer = window.setTimeout(() => setCopied(false), 2000);
        return () => window.clearTimeout(timer);
    }, [copied]);

    return (
        <Button
            variant={variant}
            size={size}
            {...props}
            icon={copied ? Check : Copy}
            className={className}
            onClick={() => {
                const refused = (why: string) =>
                    onRefused ? onRefused() : notify('error', `${why} Select the text and copy it by hand.`);
                if (!navigator.clipboard) {
                    refused('This browser blocked the clipboard.');
                    return;
                }
                navigator.clipboard.writeText(value).then(
                    () => setCopied(true),
                    () => refused('Couldn’t reach the clipboard.'),
                );
            }}
        >
            {/* Both labels share one cell so the button never changes width. */}
            <span className="grid items-center">
                <span className={cn('trim-text [grid-area:1/1]', copied && 'invisible')}>{label}</span>
                <span aria-hidden="true" className={cn('trim-text [grid-area:1/1]', !copied && 'invisible')}>
                    Copied
                </span>
            </span>
            <span role="status" className="sr-only">
                {copied ? 'Copied to the clipboard' : ''}
            </span>
        </Button>
    );
}
