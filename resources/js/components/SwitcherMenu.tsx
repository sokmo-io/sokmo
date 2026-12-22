import { useRef, type ReactNode, type RefObject } from 'react';

import { useSurface } from '@/hooks/useSurface';

interface SwitcherMenuProps {
    id: string;
    open: boolean;
    trigger: RefObject<HTMLElement | null>;
    children: ReactNode;
}

/** The list under a sidebar switcher (team, project). In the phone's More sheet it opens in place. */
export function SwitcherMenu({ id, open, trigger, children }: SwitcherMenuProps) {
    const ref = useRef<HTMLDivElement>(null);
    return useSurface(
        ref,
        open && (
            <div
                ref={ref}
                id={id}
                className="ui-popover max-lg:static lg:absolute top-full right-0 left-0 z-30 mt-1 rounded-lg bg-overlay p-1 shadow-overlay"
            >
                {children}
            </div>
        ),
        trigger,
    );
}
