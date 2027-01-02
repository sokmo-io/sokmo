import { useRef, useState } from 'react';

/** What the form in such a dialog gets. */
export interface Opened<A extends unknown[] = []> {
    /** Its request runs. */
    busy: boolean;
    /** Call it in `onStart` and `onFinish` of the request. */
    setBusy: (busy: boolean) => void;
    close: (...args: A) => void;
}

/**
 * For a dialog with a form in it. Pass what it is about, or something falsy to close it. Keep the dialog mounted,
 * and give the form in it `key={round}`: it starts fresh each time, also when the last one is still leaving.
 *
 * `shown` is what it is about. It stays while the dialog leaves, and while the request runs: the page with the
 * answer comes before the dialog closes, and would change its words. What a form sent can close only its own
 * opening, not one that came after it.
 */
export function useOpening<T, A extends unknown[] = []>(
    about: T | null | false | undefined,
    onClose: (...args: A) => void,
) {
    const open = Boolean(about);
    const wasOpen = useRef(false);
    const rounds = useRef(0);
    if (open && !wasOpen.current) rounds.current += 1;
    wasOpen.current = open;
    const round = rounds.current;

    const [sending, setSending] = useState<number | null>(null);
    const busy = sending === round;
    const shown = useRef<T | null>(null);
    if (about && !busy) shown.current = about;

    const opened: Opened<A> = {
        busy,
        setBusy: (now) => setSending((before) => (now ? round : before === round ? null : before)),
        close: (...args) => {
            if (rounds.current === round) onClose(...args);
        },
    };
    return { open, shown: shown.current, round, opened };
}
