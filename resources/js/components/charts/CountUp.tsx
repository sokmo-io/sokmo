import { useRef } from 'react';

import { formatCompact } from '@/lib/format';

import { useCountUp, useSeen } from './hooks';
import { Roll } from './Roll';

/**
 * A figure that counts up once when first seen, on a page's first visit. Later only the digits that
 * change roll. Screen readers get the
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
    const [shown, counting] = useCountUp(value, seen, ref);
    const final = format(value);
    let text = shown === value ? final : format(shown);
    // On its way a number may need more characters than at the end: "97.0" before "100", "999" before "1K".
    if (text.length > final.length) text = text.replace(/\.\d+/, '');
    if (text.length > final.length) text = final;
    return (
        <span ref={ref} className={className}>
            {/* As many characters as the final value all the way, so nothing beside it moves. */}
            <span aria-hidden="true">
                {counting ? text.padStart(final.length, '\u00a0') : <Roll value={value} text={final} />}
            </span>
            <span className="sr-only">{final}</span>
        </span>
    );
}
