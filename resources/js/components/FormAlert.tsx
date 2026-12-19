import type { ReactNode } from 'react';

import { cn } from '@/lib/cn';

import { CircleAlert, CircleCheck, Info, TriangleAlert, type LucideIcon } from 'lucide-react';

interface FormAlertProps {
    /** The messages to show; empty or missing ones are skipped. */
    messages: Array<string | null | undefined>;
    title?: ReactNode;
    className?: string;
}

/**
 * Errors that belong to an action rather than one field ("a deploy is
 * already running"). role="alert" makes screen readers say it at once.
 */
export function FormAlert({ messages, title, className }: FormAlertProps) {
    const shown = [...new Set(messages.filter((message): message is string => Boolean(message)))];
    if (shown.length === 0) {
        return null;
    }
    return (
        <div
            role="alert"
            className={cn(
                'flex items-start gap-2.5 rounded-md border border-danger-line bg-danger-muted px-3.5 py-3 text-fg outline-offset-2',
                className,
            )}
        >
            <CircleAlert size={16} strokeWidth={2} aria-hidden="true" className="mt-0.5 shrink-0 text-danger-fg" />
            <div className="flex min-w-0 flex-col gap-0.5">
                {title && <p className="text-sm leading-snug font-semibold">{title}</p>}
                {shown.map((message) => (
                    <p key={message} className="text-sm leading-snug [overflow-wrap:anywhere]">
                        {message}
                    </p>
                ))}
            </div>
        </div>
    );
}

type BannerTone = 'info' | 'success' | 'warning' | 'danger';

const bannerLook: Record<BannerTone, { box: string; icon: LucideIcon; iconClass: string }> = {
    info: { box: 'border-line bg-subtle', icon: Info, iconClass: 'text-fg-muted' },
    success: { box: 'border-success-line bg-success-muted', icon: CircleCheck, iconClass: 'text-success-fg' },
    warning: { box: 'border-attention-line bg-attention-muted', icon: TriangleAlert, iconClass: 'text-attention-fg' },
    danger: { box: 'border-danger-line bg-danger-muted', icon: CircleAlert, iconClass: 'text-danger-fg' },
};

/**
 * Primer's Banner: a tinted box with an icon, an optional title, the message
 * and optional actions on the right. Not a live region; use FormAlert for errors
 * that must be announced.
 */
export function Banner({
    tone = 'info',
    title,
    children,
    actions,
    className,
    role,
}: {
    tone?: BannerTone;
    title?: ReactNode;
    children?: ReactNode;
    actions?: ReactNode;
    className?: string;
    role?: 'alert' | 'status';
}) {
    const look = bannerLook[tone];
    const BannerIcon = look.icon;
    return (
        <div
            role={role}
            className={cn(
                'flex flex-wrap items-start gap-x-2.5 gap-y-2 rounded-md border px-3.5 py-3 text-sm text-fg',
                look.box,
                className,
            )}
        >
            <BannerIcon
                size={16}
                strokeWidth={2}
                aria-hidden="true"
                className={cn('mt-0.5 shrink-0', look.iconClass)}
            />
            <div className="flex min-w-0 flex-[1_1_240px] flex-col gap-0.5 leading-snug [overflow-wrap:anywhere]">
                {title && <p className="font-semibold">{title}</p>}
                {children && <div className="text-fg">{children}</div>}
            </div>
            {actions && <div className="flex flex-wrap items-center gap-2 max-sm:pl-6">{actions}</div>}
        </div>
    );
}
