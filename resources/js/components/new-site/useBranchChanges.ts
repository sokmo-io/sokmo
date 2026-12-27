import { useState } from 'react';

import type { FilledIn } from '@/lib/findings';

interface Read {
    place: string;
    branch: string;
    folder: string | null;
    now: FilledIn;
    before?: FilledIn;
}

/** What the form took from each branch, to say what another one changed. */
export function useBranchChanges(filled: FilledIn | null, at: Pick<Read, 'place' | 'branch' | 'folder'>) {
    const [lastRead, setLastRead] = useState<Read>();
    if (filled && lastRead?.place !== at.place) {
        const same = lastRead && lastRead.branch !== at.branch && lastRead.folder === at.folder;
        setLastRead({ ...at, now: filled, before: same ? lastRead.now : undefined });
    }
    return {
        last: lastRead?.place === at.place ? lastRead : undefined,
        forget: () => setLastRead(undefined),
    };
}
