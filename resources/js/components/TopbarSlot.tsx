import { createContext, useContext } from 'react';

/**
 * Where the desktop top bar draws the page's breadcrumb. PageHeader portals
 * its crumbs into it. Phones only need the back link.
 */
export const TopbarSlot = createContext<HTMLElement | null>(null);

export function useTopbarSlot(): HTMLElement | null {
    return useContext(TopbarSlot);
}

export const MobileBackSlot = createContext<HTMLElement | null>(null);

/** Beside the name in the top bar of a phone: the ▾ to another site or server. */
export const MobileNameSlot = createContext<HTMLElement | null>(null);
