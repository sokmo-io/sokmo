import { describe, expect, it } from 'vite-plus/test';

import { mergePages, nextHold, type Pages } from './liveFeed';

describe('nextHold', () => {
    it('follows while the reader is at the live end', () => {
        expect(nextHold(null, true, 9)).toBeNull();
    });
    it('holds at the newest item when they leave it, and stays there while more arrive', () => {
        const hold = nextHold(null, false, 9);
        expect(hold).toBe(9);
        expect(nextHold(hold, false, 12)).toBe(9);
    });
    it('first shows what waited when they come to the end of the held part, then follows', () => {
        const hold = nextHold(9, true, 12);
        expect(hold).toBe(12);
        expect(nextHold(hold, true, 12)).toBeNull();
    });
});

describe('mergePages', () => {
    const page = (
        ids: number[],
        next: string | null = null,
    ): Pages<{ id: number; created_at: string; note?: string }> => ({
        entries: ids.map((id) => ({ id, created_at: `2026-12-22T09:00:${String(id).padStart(2, '0')}Z` })),
        next,
    });
    const ids = (pages: Pages<{ id: number; created_at: string }>) => pages.entries.map((entry) => entry.id);

    it('adds new entries on top and keeps the older ones that were loaded', () => {
        const merged = mergePages(page([9, 8, 7, 6, 5], 'after-5'), page([11, 10, 9], 'after-9'));
        expect(ids(merged)).toEqual([11, 10, 9, 8, 7, 6, 5]);
        expect(merged.next).toBe('after-5');
    });
    it('adds an older page and goes on from its end', () => {
        const merged = mergePages(page([9, 8, 7], 'after-7'), page([9, 8, 7, 6, 5], 'after-5'));
        expect(ids(merged)).toEqual([9, 8, 7, 6, 5]);
        expect(merged.next).toBe('after-5');
    });
    it('takes the fresh copy of an entry that changed', () => {
        const fresh = page([2, 1]);
        fresh.entries[0].note = 'done';
        expect(mergePages(page([2, 1]), fresh).entries[0].note).toBe('done');
    });
    it('starts again when so much is new that the pages do not touch', () => {
        const fresh = page([30, 29], 'after-29');
        expect(mergePages(page([9, 8], 'after-8'), fresh)).toBe(fresh);
    });
});
