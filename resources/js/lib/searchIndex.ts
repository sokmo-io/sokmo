import { useSyncExternalStore } from 'react';

import type { PublicId } from '@/types/models';
import type { PaletteIndex } from '@/types/shared';

import { compareText } from './format';
import { panelJson } from './panelHttp';

/*
 * Every site and server of the team, for ⌘K and the fields that pick a site. No page carries it: it
 * loads when one of them is about to open, stays while you move between pages, and refreshes behind
 * what is already shown.
 */

interface SearchState {
    index: PaletteIndex | null;
    /** `moved`: another tab switched the team, so this page is out of date. */
    problem: 'failed' | 'moved' | null;
}

const EMPTY: SearchState = { index: null, problem: null };
/** Pointing at a button, focusing it and opening it are one wish. */
const FRESH_MS = 10_000;

let state = EMPTY;
let team: PublicId | null = null;
let loadedAt = 0;
let request: AbortController | null = null;
const listeners = new Set<() => void>();

function set(next: SearchState): void {
    state = next;
    listeners.forEach((listener) => listener());
}

/** Says whose sites these are. Nothing of another team or person stays. */
export function startSearchIndex(id: PublicId | null): void {
    request?.abort();
    request = null;
    team = id;
    loadedAt = 0;
    set(EMPTY);
}

export async function loadSearchIndex(): Promise<void> {
    if (!team || request || Date.now() - loadedAt < FRESH_MS) {
        return;
    }
    const current = new AbortController();
    request = current;
    if (state.problem) {
        set({ ...state, problem: null });
    }
    try {
        const index = await panelJson<PaletteIndex>({ method: 'get', url: '/search', signal: current.signal });
        if (request !== current) {
            return;
        }
        if (index.team === team) {
            loadedAt = Date.now();
            index.sites.sort((a, b) => compareText(a.name, b.name) || compareText(a.domain, b.domain));
            set({ index, problem: null });
        } else {
            set({ index: null, problem: 'moved' });
        }
    } catch {
        // A refresh that fails leaves what was there.
        if (request === current && !state.index) {
            set({ index: null, problem: 'failed' });
        }
    } finally {
        if (request === current) {
            request = null;
        }
    }
}

/** After something here changed the sites. */
export function refreshSearchIndex(): Promise<void> {
    loadedAt = 0;
    return loadSearchIndex();
}

/** For a button that opens a list of sites: it loads as the pointer or the focus gets there. */
export const loadsSearchIndex = {
    onPointerEnter: () => void loadSearchIndex(),
    onFocus: () => void loadSearchIndex(),
};

export function useSearchIndex(): SearchState {
    return useSyncExternalStore(
        (listener) => {
            listeners.add(listener);
            return () => listeners.delete(listener);
        },
        () => state,
        () => EMPTY,
    );
}
