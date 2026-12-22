import { useMemo, useState } from 'react';

import type { PublicId } from '@/types/models';

export interface Selection {
    /** The rows show tick boxes. */
    on: boolean;
    chosen: ReadonlySet<PublicId>;
    start: () => void;
    stop: () => void;
    toggle: (id: PublicId) => void;
    set: (ids: PublicId[]) => void;
}

/** Choosing several rows of a list. A choice stays while a search hides its row, and goes with the row. */
export function useSelection(ids: PublicId[]): Selection {
    const [on, setOn] = useState(false);
    const [picked, setPicked] = useState<ReadonlySet<PublicId>>(new Set());
    const [actions] = useState(() => ({
        start: () => setOn(true),
        stop: () => {
            setOn(false);
            setPicked(new Set());
        },
        toggle: (id: PublicId) =>
            setPicked((last) => {
                const next = new Set(last);
                if (!next.delete(id)) next.add(id);
                return next;
            }),
        set: (all: PublicId[]) => setPicked(new Set(all)),
    }));
    const chosen = useMemo(() => new Set(ids.filter((id) => picked.has(id))), [ids, picked]);
    return { on, chosen, ...actions };
}
