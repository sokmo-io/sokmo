import type { Ref } from 'react';

import { canMove } from '@/lib/motion';

/**
 * The faces, each 3:1 or more on every page and card of the ready themes. They are only colours: no state has them.
 * The gaps and the dots are holes, so they have the colour of the button.
 */
export const faces = [
    [
        '#d45e00',
        'M12.84 3.18Q14 2.6 15.16 3.18L22.84 7.02Q24 7.6 22.84 8.18L15.16 12.02Q14 12.6 12.84 12.02L5.16 8.18Q4 7.6 5.16 7.02ZM15.66 8.43C14.74 8.89 13.26 8.89 12.34 8.43C11.42 7.97 11.42 7.23 12.34 6.77C13.26 6.31 14.74 6.31 15.66 6.77C16.58 7.23 16.58 7.97 15.66 8.43Z',
    ],
    [
        '#8e66f9',
        'M4 10.94Q4 9.84 4.98 10.33L12.02 13.84Q13 14.34 13 15.44L13 23.74Q13 24.84 12.02 24.34L4.98 20.83Q4 20.34 4 19.24ZM7.8 14.64C7.8 15.3 7.26 15.57 6.6 15.24C5.94 14.9 5.4 14.1 5.4 13.44C5.4 12.77 5.94 12.5 6.6 12.84C7.26 13.17 7.8 13.97 7.8 14.64ZM11.6 21.24C11.6 21.9 11.06 22.17 10.4 21.84C9.74 21.5 9.2 20.7 9.2 20.04C9.2 19.37 9.74 19.1 10.4 19.44C11.06 19.77 11.6 20.57 11.6 21.24Z',
    ],
    [
        '#00927d',
        'M24 10.94Q24 9.84 23.02 10.33L15.98 13.84Q15 14.34 15 15.44L15 23.74Q15 24.84 15.98 24.34L23.02 20.83Q24 20.34 24 19.24ZM20.5 19.49C20.5 20.15 21.04 20.42 21.7 20.09C22.36 19.75 22.9 18.95 22.9 18.29C22.9 17.62 22.36 17.35 21.7 17.69C21.04 18.02 20.5 18.82 20.5 19.49ZM18.3 17.94C18.3 18.6 18.84 18.87 19.5 18.54C20.16 18.2 20.7 17.4 20.7 16.74C20.7 16.07 20.16 15.8 19.5 16.14C18.84 16.47 18.3 17.27 18.3 17.94ZM16.1 16.39C16.1 17.05 16.64 17.32 17.3 16.99C17.96 16.65 18.5 15.85 18.5 15.19C18.5 14.52 17.96 14.25 17.3 14.59C16.64 14.92 16.1 15.72 16.1 16.39Z',
    ],
] as const;

export function Die({ ref }: { ref?: Ref<SVGSVGElement> }) {
    return (
        <svg ref={ref} viewBox="0 0 28 28" width="28" height="28" aria-hidden="true" className="surprise-die shrink-0">
            {faces.map(([colour, path]) => (
                <path key={colour} d={path} fill={colour} fillRule="evenodd" />
            ))}
        </svg>
    );
}

/** A softer ease-out than elsewhere: with the usual one, a third of a whole turn is over in the first frame. */
const SOFT_OUT = 'cubic-bezier(0.33, 1, 0.68, 1)';

/** It rolls once and lands. Another press starts it again. */
export function rollDie(die: SVGSVGElement | null): void {
    if (!die) return;
    for (const roll of die.getAnimations?.() ?? []) roll.finish();
    if (!canMove()) return;
    die.animate?.(
        [
            { transform: 'translateY(0) rotate(-360deg)' },
            { transform: 'translateY(-4px) rotate(-150deg)', offset: 0.55 },
            { transform: 'translateY(0) rotate(0deg)' },
        ],
        { duration: 300, easing: SOFT_OUT },
    );
}
