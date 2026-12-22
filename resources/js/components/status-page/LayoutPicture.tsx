import type { StatusPageLayout } from '@/types/models';

const bars = (x: number, y: number, count: number, step: number, height: number) =>
    Array.from({ length: count }, (_, index) => (
        <rect key={`${x}-${y}-${index}`} x={x + index * step} y={y} width={step - 1.5} height={height} rx="0.75" />
    ));

/** How a layout puts the sites on the page: names in grey, days in green. */
export function LayoutPicture({ layout }: { layout: StatusPageLayout }) {
    return (
        <svg viewBox="0 0 96 60" aria-hidden="true" className="w-full">
            {layout === 'classic' &&
                [8, 34].map((y) => (
                    <g key={y}>
                        <rect x="8" y={y} width="26" height="4" rx="2" className="fill-fg-muted/55" />
                        <g className="fill-mark">{bars(8, y + 8, 16, 5.1, 10)}</g>
                    </g>
                ))}
            {layout === 'compact' &&
                [8, 21, 34, 47].map((y, index) => (
                    <g key={y}>
                        <rect
                            x="8"
                            y={y + 1}
                            width={[24, 18, 28, 20][index]}
                            height="4"
                            rx="2"
                            className="fill-fg-muted/55"
                        />
                        <g className="fill-mark">{bars(46, y, 12, 3.6, 6)}</g>
                    </g>
                ))}
            {layout === 'cards' &&
                [6, 32].flatMap((y) =>
                    [7, 50].map((x) => (
                        <g key={`${x}-${y}`}>
                            <rect
                                x={x}
                                y={y}
                                width="39"
                                height="22"
                                rx="2.5"
                                strokeWidth="1"
                                className="fill-none stroke-line-strong"
                            />
                            <rect x={x + 4} y={y + 4} width="16" height="3.5" rx="1.75" className="fill-fg-muted/55" />
                            <g className="fill-mark">{bars(x + 4, y + 11, 9, 3.6, 7)}</g>
                        </g>
                    )),
                )}
        </svg>
    );
}
