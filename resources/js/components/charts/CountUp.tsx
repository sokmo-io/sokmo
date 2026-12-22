import { useRef } from 'react';

import { formatCompact } from '@/lib/format';

import { useCountUp, useSeen } from './hooks';

/**
 * A figure that counts up once when first seen, on a page's first visit. Screen readers get the
 * final value at once; the moving digits are hidden from them.
 */
export function CountUp({
    value,
    format = formatCompact,
    className,
}: {
    value: number;
    format?: (value: number) => string;
    className?: string;
}) {
    const ref = useRef<HTMLSpanElement>(null);
    const seen = useSeen(ref);
    const shown = useCountUp(value, seen, ref);
    const final = format(value);
    return (
        <span ref={ref} className={className}>
            <span aria-hidden="true" className="inline-block text-right" style={{ minWidth: `${final.length}ch` }}>
                {shown === value ? final : format(shown)}
            </span>
            <span className="sr-only">{final}</span>
        </span>
    );
}
