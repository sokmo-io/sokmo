import { cn } from '@/lib/cn';

interface SpinnerProps {
    size?: number;
    className?: string;
    /** Spoken text; leave empty when the button's label already says what is happening. */
    label?: string;
}

/**
 * A small ring that turns. Under reduced motion it stands still as a
 * three-quarter ring, which still reads as "busy".
 */
export function Spinner({ size = 16, className, label }: SpinnerProps) {
    return (
        <span
            role={label ? 'status' : undefined}
            aria-hidden={label ? undefined : true}
            className={cn('inline-grid shrink-0 place-items-center', className)}
            style={{ width: size, height: size }}
        >
            <svg width={size} height={size} viewBox="0 0 16 16" fill="none" className="motion-safe:animate-spin">
                <circle cx="8" cy="8" r="6.5" stroke="currentColor" strokeOpacity="0.25" strokeWidth="2" />
                <path d="M14.5 8A6.5 6.5 0 0 0 8 1.5" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
            </svg>
            {label && <span className="sr-only">{label}</span>}
        </span>
    );
}
