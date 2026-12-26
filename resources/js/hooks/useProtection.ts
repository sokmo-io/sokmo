import { router } from '@inertiajs/react';
import { useCallback, useEffect, useState } from 'react';

import { panelJson } from '@/lib/panelHttp';
import { joinLines } from '@/lib/protection';
import type { ProtectionAllow, ProtectionCheck, ProtectionMode, ProtectionSeen, PublicId } from '@/types/models';

const EVERY = 60_000;

/** Asks the server who was stopped, and again every minute while somebody looks. The panel keeps none of it. */
export function useSeen(
    siteId: PublicId,
    active: boolean,
    /** Changes when the answer would. */
    version: string,
) {
    const [seen, setSeen] = useState<ProtectionSeen>();
    const [failed, setFailed] = useState(false);
    const [asking, setAsking] = useState(false);

    const ask = useCallback(
        async (signal?: AbortSignal) => {
            setAsking(true);
            try {
                const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
                const answer = await panelJson<ProtectionSeen>({
                    method: 'get',
                    url: `/sites/${siteId}/protection/seen?zone=${encodeURIComponent(zone)}`,
                    signal,
                });
                if (signal?.aborted) return;
                setSeen({ ...answer, lines: joinLines(answer.lines) });
                setFailed(false);
            } catch {
                if (!signal?.aborted) setFailed(true);
            } finally {
                if (!signal?.aborted) setAsking(false);
            }
        },
        [siteId],
    );

    useEffect(() => {
        if (!active) return;
        const controller = new AbortController();
        void ask(controller.signal);
        const timer = window.setInterval(() => {
            if (!document.hidden) void ask(controller.signal);
        }, EVERY);
        return () => {
            controller.abort();
            window.clearInterval(timer);
        };
    }, [active, ask, version]);

    const silent = failed || seen?.silence === 'no_answer';
    return {
        /** What it said, also a minute ago. Nothing while it is silent. */
        seen: active && seen && !seen.silence ? seen : undefined,
        silent: active && silent,
        /** The first answer is on its way. */
        waiting: active && !seen && !failed,
        asking,
        again: () => void ask(),
    };
}

/** What changes. Only this goes to the server. */
export interface ProtectionChange {
    mode?: ProtectionMode;
    scanners?: boolean;
    limits?: boolean;
    sign_in?: { on?: boolean; per_minute?: number; path?: string };
    site?: { on?: boolean; per_minute?: number };
    uploads?: { on?: boolean; arrive?: boolean; open?: boolean };
    keep?: ProtectionCheck;
}

/** Where on the page something is saved, so that a refusal stands beside it. */
export type ProtectionPlace =
    | 'held'
    | 'modes'
    | 'watch'
    | 'question'
    | 'alert'
    | 'scanners'
    | 'limits'
    | 'checks'
    | 'uploads'
    | 'allowed'
    | 'dialog';

/** Saves changes one after the other. While one is on its way, the page shows it as chosen. */
export function useProtectionSave(siteId: PublicId) {
    const [pending, setPending] = useState<{ place: ProtectionPlace; change?: ProtectionChange; undo?: PublicId }>();
    const [refused, setRefused] = useState<{ place: ProtectionPlace; undo?: PublicId; messages: string[] }>();
    const url = `/sites/${siteId}/protection`;

    function options(place: ProtectionPlace, more: { change?: ProtectionChange; undo?: PublicId }, done?: () => void) {
        return {
            preserveScroll: true,
            onStart: () => {
                setPending({ place, ...more });
                setRefused(undefined);
            },
            onSuccess: () => done?.(),
            onError: (errors: Record<string, string>) =>
                setRefused({ place, undo: more.undo, messages: Object.values(errors) }),
            onFinish: () => setPending(undefined),
        };
    }

    return {
        pending,
        busy: pending !== undefined,
        /** What was refused at this place, or for this one of the allowed. */
        refusedAt: (place: ProtectionPlace, undo?: PublicId) =>
            refused?.place === place && refused.undo === undo ? refused.messages : [],
        forget: () => setRefused(undefined),
        put(place: ProtectionPlace, change: ProtectionChange, done?: () => void) {
            router.put(url, { ...change }, options(place, { change }, done));
        },
        allow(allowed: ProtectionAllow, done?: () => void) {
            router.post(`${url}/allowed`, { ...allowed }, options('dialog', {}, done));
        },
        undo(id: PublicId) {
            router.delete(`${url}/allowed/${id}`, options('allowed', { undo: id }));
        },
    };
}

export type ProtectionSave = ReturnType<typeof useProtectionSave>;
