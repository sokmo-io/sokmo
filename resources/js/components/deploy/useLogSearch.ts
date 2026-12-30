import {
    useEffect,
    useLayoutEffect,
    useRef,
    useState,
    type KeyboardEvent as ReactKeyboardEvent,
    type RefObject,
} from 'react';

import { useHotkeysOn } from '@/hooks/useHotkeys';
import type { LogLine } from '@/types/models';

import { lineNumber } from './logLines';
import type { Level } from './useLogFilter';
import { useLogMatches } from './useLogMatches';

/** Searches the filtered lines and steps through each occurrence in reading order. */
export function useLogSearch(lines: LogLine[], indices: number[]) {
    const [query, setQuery] = useState('');
    const [matchIndex, setMatchIndex] = useState(0);
    const search = useRef<HTMLInputElement>(null);
    const q = query.trim().toLowerCase();
    const { matches, matchesPerLine } = useLogMatches(lines, indices, q);
    const currentIndex = Math.min(matchIndex, matches.length - 1);
    const current = matches[currentIndex] ?? null;
    const matchText = q ? (current ? `${currentIndex + 1} of ${matches.length}` : 'No matches') : '';

    function step(delta: number) {
        if (matches.length === 0) {
            return;
        }
        setMatchIndex((currentIndex + delta + matches.length) % matches.length);
    }

    function onSearchKey(event: ReactKeyboardEvent<HTMLInputElement>) {
        if (event.key === 'Enter') {
            event.preventDefault();
            step(event.shiftKey ? -1 : 1);
        } else if (event.key === 'Escape') {
            if (query) {
                event.preventDefault();
                setQuery('');
            } else {
                search.current?.blur();
            }
        }
    }

    return {
        search,
        query,
        setQuery,
        q,
        matches,
        matchesPerLine,
        current,
        matchText,
        step,
        onSearchKey,
        setMatchIndex,
    };
}

/** Centres the match after line jumps and resets the position when the search narrows. */
export function useLogMatchPosition(
    { current, q, setMatchIndex }: ReturnType<typeof useLogSearch>,
    lines: LogLine[],
    level: Level,
    pickId: string | undefined,
    scrollToLine: (line: number, page: boolean, center: boolean) => void,
) {
    // The current match follows Enter and Shift+Enter.
    useLayoutEffect(() => {
        if (current) {
            scrollToLine(lineNumber(lines, current.index), false, true);
        }
        // Scroll when the match moves, not on every row change.
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [current?.index, current?.nth, q]);

    useEffect(() => setMatchIndex(0), [q, level]);

    // Not when the part is given back: the reader is at the live end then, and a match would lead away from it.
    useEffect(() => {
        if (pickId !== undefined) setMatchIndex(0);
    }, [pickId]);
}

function isTyping(target: EventTarget | null): boolean {
    return (
        target instanceof HTMLElement &&
        Boolean(target.closest('input, textarea, select, [contenteditable=""], [contenteditable="true"]'))
    );
}

/** Focuses the search field with / while single-key shortcuts are enabled. */
export function useLogShortcut(search: RefObject<HTMLInputElement | null>) {
    const hotkeysOn = useHotkeysOn();
    useEffect(() => {
        if (!hotkeysOn) return;
        const onKey = (event: KeyboardEvent) => {
            if (event.key !== '/' || event.metaKey || event.ctrlKey || event.altKey || event.defaultPrevented) {
                return;
            }
            if (isTyping(event.target) || document.querySelector('dialog[open], [role="menu"]:not([inert])')) {
                return;
            }
            event.preventDefault();
            search.current?.focus();
            search.current?.select();
        };
        window.addEventListener('keydown', onKey);
        return () => window.removeEventListener('keydown', onKey);
    }, [hotkeysOn]);
    return hotkeysOn;
}
