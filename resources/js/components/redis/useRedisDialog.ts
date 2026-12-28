import { useState } from 'react';

import type { SiteRedis } from '@/types/redis';

/**
 * A dialog about the Redis that the page had when it opened. Somebody else can replace that one while a person reads,
 * and a yes is never for the new one. So the dialog closes then, and what it sends names the Redis it was about.
 */
export function useRedisDialog(page: SiteRedis) {
    /** Undefined while it is closed, null while the site has none. */
    const [about, setAbout] = useState<number | null>();
    const redis = page.redis?.id ?? null;
    if (about !== undefined && about !== redis) setAbout(undefined);
    return {
        open: about !== undefined,
        /** The Redis that it is about, while it is open. */
        redis: about ?? 0,
        ask: () => setAbout(redis),
        close: () => setAbout(undefined),
    };
}

export type RedisDialog = ReturnType<typeof useRedisDialog>;
