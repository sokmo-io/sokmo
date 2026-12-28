import { router } from '@inertiajs/react';
import { useState } from 'react';

import type { RedisPlaces } from '@/types/redis';

/** Only what a person changes. Somebody else can have moved the rest since the page was shown. */
type Moves = Partial<RedisPlaces>;

type Wish =
    /** With the Redis of the page when it finishes a setup that was cut off. */
    | { kind: 'add'; redis?: number; limit_mb: number; places: Moves; replaces: string[] }
    | { kind: 'limit'; redis: number; limit_mb: number }
    | { kind: 'move'; redis: number; places: Moves; replaces: string[] }
    | { kind: 'remove'; redis: number };

/** Sends what a person asks for. The page shows the work itself as soon as the server took it. */
export function useRedisSave(siteId: string) {
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);

    function save(wish: Wish, onSuccess?: () => void) {
        setError(null);
        const options = {
            preserveScroll: true,
            preserveState: true,
            onStart: () => setBusy(true),
            onSuccess,
            onError: (errors: Record<string, string>) =>
                setError(Object.values(errors)[0] ?? 'Sokmo could not start this. Please try again.'),
            onFinish: () => setBusy(false),
        };
        const at = `/sites/${siteId}/redis`;
        switch (wish.kind) {
            case 'add':
                return router.post(
                    at,
                    { redis: wish.redis, limit_mb: wish.limit_mb, ...wish.places, replaces: wish.replaces },
                    options,
                );
            // The Redis that the dialog was about. Somebody can have replaced it since, and then the panel refuses.
            case 'limit':
                return router.put(at, { redis: wish.redis, limit_mb: wish.limit_mb }, options);
            case 'move':
                return router.put(
                    `${at}/places`,
                    { redis: wish.redis, ...wish.places, replaces: wish.replaces },
                    options,
                );
            case 'remove':
                return router.delete(at, { ...options, data: { redis: wish.redis, data_goes: true } });
        }
    }

    return { busy, error, save, forget: () => setError(null) };
}

export type RedisSave = ReturnType<typeof useRedisSave>;
