import type { ReactNode, SVGProps } from 'react';

import { cn } from '@/lib/cn';

/*
 * Sokmo's own line icons: drawn on a 16 x 16 grid with a 1.5px round
 * stroke, as in direction E. Each icon takes lucide's props (size,
 * strokeWidth, className) so it drops in where a lucide icon was.
 * Decorative unless given `aria-label`.
 */

export interface GlyphProps extends Omit<SVGProps<SVGSVGElement>, 'ref'> {
    size?: number | string;
    strokeWidth?: number | string;
    /** Ignored: kept so lucide call sites compile unchanged. */
    absoluteStrokeWidth?: boolean;
}

export type GlyphComponent = ((props: GlyphProps) => ReactNode) & { displayName?: string };

export function glyph(name: string, body: ReactNode, opts: { fill?: boolean } = {}): GlyphComponent {
    function Glyph({ size = 16, strokeWidth = 1.5, className, absoluteStrokeWidth: _absolute, ...rest }: GlyphProps) {
        const labelled = rest['aria-label'] !== undefined;
        // Drawn at 16 units: a stroke given for lucide's 24-unit grid is scaled to match.
        const width = Number(strokeWidth) > 1.75 ? 1.75 : Number(strokeWidth);
        return (
            <svg
                xmlns="http://www.w3.org/2000/svg"
                width={size}
                height={size}
                viewBox="0 0 16 16"
                fill={opts.fill ? 'currentColor' : 'none'}
                stroke={opts.fill ? 'none' : 'currentColor'}
                strokeWidth={width}
                strokeLinecap="round"
                strokeLinejoin="round"
                aria-hidden={labelled ? undefined : true}
                role={labelled ? 'img' : undefined}
                focusable="false"
                className={cn('shrink-0', className)}
                {...rest}
            >
                {body}
            </svg>
        );
    }
    Glyph.displayName = name;
    return Glyph;
}
