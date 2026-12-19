import type { ReactNode } from 'react';

import { cn } from '@/lib/cn';
import { toneClasses, toneDot, toneFilled, type StatusLook, type Tone } from '@/lib/status';

import { Icon } from './Icon';

interface BadgeProps {
    tone?: Tone;
    children: ReactNode;
    className?: string;
    mono?: boolean;
}

/** A small outlined label, as Primer's Label: 20px tall, 12px text. */
export function Badge({ tone = 'neutral', children, className, mono = false }: BadgeProps) {
    return (
        <span
            className={cn(
                'inline-flex h-5 max-w-full items-center gap-1 rounded-full border px-2 text-xs leading-none font-medium whitespace-nowrap',
                mono && 'font-mono text-[11px]',
                toneClasses[tone],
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

/** A status label with a coloured dot; a moving state's dot pulses. */
export function StatusBadge({ look, detail, className }: StatusBadgeProps) {
    return (
        <Badge tone={look.tone} className={className}>
            <StatusDot tone={look.tone} pulse={look.tone === 'warn'} />
            <span className="truncate">
                {look.label}
                {detail && <span className="font-normal opacity-80"> {detail}</span>}
            </span>
        </Badge>
    );
}

/** A filled state label for page headers, as Primer's StateLabel (Open, Closed, Merged). */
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
                'inline-flex shrink-0 items-center gap-1 rounded-full font-medium whitespace-nowrap',
                size === 'md' ? 'h-7 px-3 text-sm' : 'h-6 px-2 text-xs',
                toneFilled[look.tone],
                className,
            )}
        >
            <Icon
                name={look.icon}
                size={size === 'md' ? 16 : 14}
                className={cn(look.tone === 'warn' && 'motion-safe:animate-spin [animation-duration:2s]')}
            />
            {look.label}
        </span>
    );
}

/** A solid status dot. */
export function StatusDot({
    tone,
    pulse = false,
    size = 8,
    className,
}: {
    tone: Tone;
    pulse?: boolean;
    size?: number;
    className?: string;
}) {
    return (
        <span
            aria-hidden="true"
            className={cn(
                'inline-block shrink-0 rounded-full',
                toneDot[tone],
                pulse && 'motion-safe:animate-pulse-dot',
                className,
            )}
            style={{ width: size, height: size }}
        />
    );
}
