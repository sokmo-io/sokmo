import { useLayoutEffect, useRef, useState } from 'react';

import { canMove } from '@/lib/motion';

/**
 * A figure that rolls once when its value changes: only the digits that differ move, counted from the right.
 * Screen readers get the text as a whole. The figure needs tabular digits.
 */
export function Roll({ value, text }: { value: number; text: string }) {
    const last = useRef({ value, text });
    const [old, setOld] = useState<string | null>(null);
    useLayoutEffect(() => {
        const before = last.current;
        last.current = { value, text };
        if (before.value !== value) setOld(before.text !== text && canMove() ? before.text : null);
    }, [value, text]);

    if (old === null || old === text) return text;
    return (
        <>
            <span className="sr-only">{text}</span>
            <span aria-hidden="true" onAnimationEnd={() => setOld(null)}>
                {Array.from(text, (digit, index) => {
                    const place = text.length - index;
                    const from = old.at(-place);
                    if (from === digit) return digit;
                    return (
                        <span key={`${place}${from}${digit}`} className="ui-roll">
                            <span>{digit}</span>
                            <span>{from}</span>
                        </span>
                    );
                })}
            </span>
        </>
    );
}
