import { useRef, useState, type CSSProperties, type ReactElement } from 'react';
import { createPortal } from 'react-dom';

import { useSurface } from '@/hooks/useSurface';

import { Tooltip } from '../Tooltip';

interface Point {
    name: string;
    detail: string;
    left: number;
    top: number;
}

/** One tooltip for a chart of many small marks, over the mark that is hovered or focused. */
export function usePointTip(): {
    show: (mark: HTMLElement, name: string, detail: string) => void;
    hide: () => void;
    tip: ReactElement | null;
} {
    const [point, setPoint] = useState<Point | null>(null);
    const ref = useRef<HTMLDivElement>(null);
    const left = point ? Math.min(Math.max(point.left, 90), window.innerWidth - 90) : 0;
    const tip = useSurface(
        ref,
        point &&
            createPortal(
                <Tooltip
                    ref={ref}
                    className="ui-tip -translate-x-1/2 -translate-y-full"
                    style={
                        {
                            left,
                            top: point.top - 8,
                            '--tip-origin': `calc(50% + ${point.left - left}px) 100%`,
                        } as CSSProperties
                    }
                >
                    <span className="block truncate" title={point.name}>
                        {point.name}
                    </span>
                    <small className="mt-0.5 block font-mono text-[10.5px] text-fg-muted">{point.detail}</small>
                </Tooltip>,
                document.body,
            ),
    );
    return {
        show(mark, name, detail) {
            const rect = mark.getBoundingClientRect();
            setPoint({ name, detail, left: rect.left + rect.width / 2, top: rect.top });
        },
        hide: () => setPoint(null),
        tip: tip as ReactElement | null,
    };
}
