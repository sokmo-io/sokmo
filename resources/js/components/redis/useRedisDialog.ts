import { useState } from 'react';

import type { SiteRedis } from '@/types/redis';

/**
 * A dialog about the Redis that the page had when it opened. Somebody else can replace that one while a person reads,
 * and a yes is never for the new one. So the dialog closes then, and what it sends names the Redis it was about.
 */
export function useRedisDialog(page: SiteRedis) {
    const [about, setAbout] = useState<number | null>(null);
    const redis = page.redis?.id ?? null;
    if (about !== null && about !== redis) setAbout(null);
    return {
        open: about !== null,
        /** The Redis that it is about, while it is open. */
        redis: about ?? 0,
        ask: () => setAbout(redis),
        close: () => setAbout(null),
    };
}

export type RedisDialog = ReturnType<typeof useRedisDialog>;
