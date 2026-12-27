import type { ReactNode, SVGProps } from 'react';

import { cn } from '@/lib/cn';

/** The sizes an icon may have. With one line width for all, icons beside each other look like one set. */
export type IconSize = 12 | 14 | 16 | 18 | 20 | 24;

export interface GlyphProps extends Omit<SVGProps<SVGSVGElement>, 'ref' | 'strokeWidth'> {
    size?: IconSize;
}

export type GlyphComponent = ((props: GlyphProps) => ReactNode) & { displayName?: string };

export function glyph(
    name: string,
    body: ReactNode,
    opts: { fill?: boolean; /** Drawn past its box on both sides. */ wide?: boolean } = {},
): GlyphComponent {
    function Glyph({ size = 16, className, ...rest }: GlyphProps) {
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
                strokeWidth={1.5}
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
