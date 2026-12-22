/**
 * Live feeds have an end where new items arrive: the bottom of a log, the top of the Diary. A reader who
 * scrolled away from it keeps the page as it was: the feed ends at the held item until they come back.
 * `null` means that they follow the live end.
 */
export type Hold<Id> = Id | null;

export function nextHold<Id>(hold: Hold<Id>, atEnd: boolean, newest: Id): Hold<Id> {
    if (!atEnd) return hold ?? newest;
    // The end of a held feed is not the live end yet: first show what waited, then follow.
    return hold === null || hold === newest ? null : newest;
}

interface Dated {
    id: number;
    created_at: string;
}

export interface Pages<T> {
    entries: T[];
    /** Where the entries older than these are. */
    next: string | null;
}

/** Adds a fresh first page, or an older one, to the entries that are already there. Newest first. */
export function mergePages<T extends Dated>(known: Pages<T>, incoming: Pages<T>): Pages<T> {
    const fresh = new Set(incoming.entries.map((entry) => entry.id));
    // Nothing in common: more arrived than one page holds, and keeping the old ones would hide the gap.
    if (!known.entries.some((entry) => fresh.has(entry.id))) return incoming;
    const entries = [...incoming.entries, ...known.entries.filter((entry) => !fresh.has(entry.id))].sort(
        (a, b) => Number(b.created_at > a.created_at) - Number(b.created_at < a.created_at) || b.id - a.id,
    );
    const goesFurther = fresh.has(entries[entries.length - 1].id);
    return { entries, next: goesFurther ? incoming.next : known.next };
}
