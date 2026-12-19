import { createContext, useContext } from 'react';

/**
 * Where the desktop top bar draws the page's breadcrumb. PageHeader portals
 * its crumbs into it; below 1024px the top bar is hidden and the crumbs stay
 * in the page.
 */
export const TopbarSlot = createContext<HTMLElement | null>(null);

export function useTopbarSlot(): HTMLElement | null {
    return useContext(TopbarSlot);
}
