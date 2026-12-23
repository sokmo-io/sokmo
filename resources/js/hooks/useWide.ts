import { useSyncExternalStore } from 'react';

const query = '(min-width: 1024px)';

/** Whether the menus stand beside the page. Below that the page has its own way to do things. */
export function useWide(): boolean {
    return useSyncExternalStore(
        (changed) => {
            const media = window.matchMedia(query);
            media.addEventListener('change', changed);
            return () => media.removeEventListener('change', changed);
        },
        () => window.matchMedia(query).matches,
        () => true,
    );
}
