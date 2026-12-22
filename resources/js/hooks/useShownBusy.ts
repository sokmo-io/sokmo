import { useEffect, useRef, useState } from 'react';

/** Work that is done sooner shows no spinner, bar or dimmed page. */
export const SHOW_AFTER_MS = 300;
/** What did show stays at least this long, so it never flashes. */
export const SHOWN_FOR_MS = 500;

/** Whether to show that something is busy: not for quick work, and never for only a moment. */
export function useShownBusy(busy: boolean): boolean {
    const [shown, setShown] = useState(false);
    const since = useRef(0);
    useEffect(() => {
        since.current = Date.now();
    }, [shown]);
    useEffect(() => {
        if (busy === shown) return;
        const wait = busy ? SHOW_AFTER_MS : Math.max(0, since.current + SHOWN_FOR_MS - Date.now());
        const timer = window.setTimeout(() => setShown(busy), wait);
        return () => window.clearTimeout(timer);
    }, [busy, shown]);
    return shown;
}
