import type { CSSProperties, ReactNode } from 'react';
import { createPortal } from 'react-dom';

import { useLook } from '@/hooks/useTheme';
import { menuLook } from '@/lib/theme';

/**
 * What opens from the menu but lies on the page, such as a dialog, has the colours of the page. It is never in the menu
 * itself, also when that is quiet: a form that is open would lose its words when the colour changes.
 */
export function OnThePage({ children }: { children: ReactNode }) {
    return typeof document === 'undefined' ? children : createPortal(children, document.body);
}

/** What the element around a menu gets, so that all in it has the colours of the menu. Nothing when it is quiet. */
export function useMenuColours(): { own: boolean; props: object } {
    const { theme } = useLook();
    const look = menuLook(theme);
    return look
        ? { own: true, props: { 'data-theme': look.base, style: look.set as CSSProperties } }
        : { own: false, props: {} };
}
