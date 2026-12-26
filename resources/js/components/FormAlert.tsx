import type { ReactNode } from 'react';

import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import type { GuideName } from '@/lib/guides';

import { Alert, Check, Info } from '@/components/icons';
import type { GlyphComponent } from '@/components/icons';

import { GuideLink } from './GuideLink';
import { FoldedNotice } from './Phone';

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
                'flex items-start gap-3 rounded-lg border border-danger-line bg-danger-muted px-3 py-2.5 text-fg outline-offset-2',
                className,
            )}
        >
            <span
                aria-hidden="true"
                className="grid size-6 shrink-0 place-items-center rounded-md bg-danger-muted text-danger-fg light:bg-panel"
            >
                <Alert size={14} />
            </span>
            <div className="flex min-w-0 flex-col gap-0.5 pt-[3px]">
                {title && <p className="text-[12.5px] leading-snug font-semibold">{title}</p>}
                {shown.map((message) => (
                    <p key={message} className="text-[12.5px] leading-snug [overflow-wrap:anywhere]">
                        {message}
                    </p>
                ))}
            </div>
        </div>
    );
}

type BannerTone = 'info' | 'success' | 'warning' | 'danger';

const bannerLook: Record<BannerTone, { box: string; chip: string; icon: GlyphComponent }> = {
    info: {
        box: 'border-line bg-subtle',
        chip: 'bg-raised text-fg-2',
        icon: Info,
    },
    success: {
        box: 'border-success-line bg-success-muted',
        chip: 'bg-success-muted text-success-fg light:bg-panel',
        icon: Check,
    },
    warning: {
        box: 'border-attention-line bg-attention-muted',
        chip: 'bg-attention-muted text-attention-fg light:bg-panel',
        icon: Alert,
    },
    danger: {
        box: 'border-danger-line bg-danger-muted',
        chip: 'bg-danger-muted text-danger-fg light:bg-panel',
        icon: Alert,
    },
};

/**
 * A callout: a tinted plane with a status mark, an optional title, the message
 * and optional actions on the right. Not a live region; use FormAlert for errors
 * that must be announced.
 */
export function Banner({
    tone = 'info',
    title,
    children,
    guide,
    actions,
    folded = false,
    className,
    role,
}: {
    tone?: BannerTone;
    title?: ReactNode;
    children?: ReactNode;
    guide?: GuideName;
    actions?: ReactNode;
    /** On a phone it is one row with the title, and the rest stands in its sheet. */
    folded?: boolean;
    className?: string;
    role?: 'alert' | 'status';
}) {
    const look = bannerLook[tone];
    const Glyph = look.icon;
    const roomy = useRoomy();
    if (folded && !roomy) {
        return (
            <FoldedNotice look={look} icon={Glyph} role={role} title={title} actions={actions}>
                {children}
                {guide && <GuideLink to={guide} className="mt-2 flex" />}
            </FoldedNotice>
        );
    }
    return (
        <div
            role={role}
            className={cn(
                'flex flex-wrap items-start gap-x-3 gap-y-2 rounded-lg border px-3 py-2.5 text-[12.5px] text-fg',
                look.box,
                className,
            )}
        >
            <span aria-hidden="true" className={cn('grid size-6 shrink-0 place-items-center rounded-md', look.chip)}>
                <Glyph size={14} />
            </span>
            <div className="flex min-w-0 flex-[1_1_240px] flex-col gap-0.5 pt-[3px] leading-snug [overflow-wrap:anywhere]">
                {title && <p className="font-semibold">{title}</p>}
                {children && <div className="text-fg">{children}</div>}
                {guide && <GuideLink to={guide} className="mt-0.5" />}
            </div>
            {actions && (
                <div className="ml-auto flex flex-wrap items-center justify-end gap-2 max-sm:basis-full max-sm:pl-9">
                    {actions}
                </div>
            )}
        </div>
    );
}
