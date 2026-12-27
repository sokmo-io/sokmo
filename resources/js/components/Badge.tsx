import type { ReactNode } from 'react';

import { cn } from '@/lib/cn';
import { toneText, type StatusLook, type Tone } from '@/lib/status';

import { StatusMark } from './StatusLed';

interface BadgeProps {
    tone?: Tone;
    children: ReactNode;
    className?: string;
    mono?: boolean;
}

/**
 * A short inline label, set in the tone's text colour: no pill, no fill.
 * Labels sit in the line with the words around them.
 */
export function Badge({ tone = 'neutral', children, className, mono = false }: BadgeProps) {
    return (
        <span
            className={cn(
                'inline-flex max-w-full items-center gap-1.5 text-xs leading-tight font-medium whitespace-nowrap',
                mono && 'font-mono text-meta font-normal',
                toneText[tone],
                className,
            )}
        >
            {children}
        </span>
    );
}

interface StatusBadgeProps {
    look: StatusLook;
    /** Text after the label, such as "on b7e21d0". */
    detail?: ReactNode;
    className?: string;
}

/** A status mark and its word. A healthy state stays quiet; the others take their colour. */
export function StatusBadge({ look, detail, className }: StatusBadgeProps) {
    return (
        <span
            className={cn(
                'inline-flex max-w-full min-w-0 items-center gap-1.5 text-ui leading-tight font-medium whitespace-nowrap',
                look.tone === 'ok' ? 'text-fg-muted' : toneText[look.tone],
                className,
            )}
        >
            <StatusMark tone={look.tone} />
            <span className="truncate">
                {look.label}
                {detail && <span className="font-normal text-fg-muted"> {detail}</span>}
            </span>
        </span>
    );
}

/** The state of the thing a page is about, beside its title: a larger mark and the word. */
export function StateLabel({
    look,
    size = 'md',
    className,
}: {
    look: StatusLook;
    size?: 'sm' | 'md';
    className?: string;
}) {
    return (
        <span
            className={cn(
                'inline-flex shrink-0 items-center gap-2 font-medium whitespace-nowrap',
                size === 'md' ? 'text-base' : 'text-sm',
                look.tone === 'ok' ? 'text-success-fg' : toneText[look.tone],
                className,
            )}
        >
            <StatusMark tone={look.tone} size={size === 'md' ? 14 : 12} />
            {look.label}
        </span>
    );
}

/** A status mark on its own (decorative; the words beside it say the state). */
export function StatusDot({
    tone,
    pulse = false,
    size = 10,
    className,
}: {
    tone: Tone;
    pulse?: boolean;
    size?: number;
    className?: string;
}) {
    return <StatusMark tone={tone} pulse={pulse} size={size} className={className} />;
}

const pillTone: Record<Tone, string> = {
    ok: 'bg-success-muted text-success-fg',
    warn: 'bg-attention-muted text-attention-fg',
    bad: 'bg-danger-muted text-danger-fg',
    info: 'bg-info-muted text-info-fg',
    done: 'bg-raised text-fg-muted',
    neutral: 'bg-raised text-fg-muted',
};
const pillDot: Record<Tone, string> = {
    ok: 'bg-success-fg',
    warn: 'bg-attention-fg',
    bad: 'bg-danger-fg',
    info: 'bg-info-fg',
    done: 'bg-fg-muted',
    neutral: 'bg-fg-muted',
};

/** A state as E's small mono pill: a dot and a word ("Up · 200", "Rolled back"). */
export function StatusPill({
    tone,
    pulse = tone === 'info',
    children,
    className,
}: {
    tone: Tone;
    /** Off for blue news that is not at work, such as "v1.2 is ready". */
    pulse?: boolean;
    children: ReactNode;
    className?: string;
}) {
    return (
        <span
            className={cn(
                'inline-flex h-[22px] shrink-0 items-center gap-1.5 rounded-full px-2 font-mono text-[11px] font-medium tracking-[0.02em] whitespace-nowrap',
                pillTone[tone],
                className,
            )}
        >
            <i
                aria-hidden="true"
                className={cn('size-1.5 rounded-full', pillDot[tone], pulse && 'animate-pulse-dot')}
            />
            {children}
        </span>
    );
}
