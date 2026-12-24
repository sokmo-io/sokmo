import { useSyncExternalStore } from 'react';

function useQuery(query: string): boolean {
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

/** Whether the menus stand beside the page. Below that the page has its own way to do things. */
export const useWide = () => useQuery('(min-width: 1024px)');

/** Whether a name, its picture and its field have room beside each other. A phone opens them in a sheet. */
export const useRoomy = () => useQuery('(min-width: 640px)');

/** Whether the page of a site has its second column. Without it the cards follow each other by weight. */
export const useTwoColumns = () => useQuery('(min-width: 1280px)');
