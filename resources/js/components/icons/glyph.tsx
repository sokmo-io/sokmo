import type { ReactNode, SVGProps } from 'react';

import { cn } from '@/lib/cn';

export interface GlyphProps extends Omit<SVGProps<SVGSVGElement>, 'ref'> {
    size?: number | string;
    strokeWidth?: number | string;
    /** Ignored: kept so lucide call sites compile unchanged. */
    absoluteStrokeWidth?: boolean;
}

export type GlyphComponent = ((props: GlyphProps) => ReactNode) & { displayName?: string };

export function glyph(
    name: string,
    body: ReactNode,
    opts: { fill?: boolean; /** Drawn past its box on both sides. */ wide?: boolean } = {},
): GlyphComponent {
    function Glyph({ size = 16, strokeWidth = 1.5, className, absoluteStrokeWidth: _absolute, ...rest }: GlyphProps) {
        const labelled = rest['aria-label'] !== undefined;
        return (
            <svg
                xmlns="http://www.w3.org/2000/svg"
                width={size}
                height={size}
                viewBox="0 0 16 16"
                overflow={opts.wide ? 'visible' : undefined}
                fill={opts.fill ? 'currentColor' : 'none'}
                stroke={opts.fill ? 'none' : 'currentColor'}
                strokeWidth={strokeWidth}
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
