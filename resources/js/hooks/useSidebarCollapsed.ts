import { useCallback } from 'react';

import { usePersistentChoice } from './usePersistentChoice';

const modes = ['expanded', 'collapsed'] as const;

export function useSidebarCollapsed(): [boolean, (next: boolean) => void] {
    const [mode, setMode] = usePersistentChoice('sokmo:sidebar', modes, 'expanded');
    const set = useCallback((next: boolean) => setMode(next ? 'collapsed' : 'expanded'), [setMode]);
    return [mode === 'collapsed', set];
}
