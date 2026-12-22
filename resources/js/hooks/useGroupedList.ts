import { router } from '@inertiajs/react';
import { flushSync } from 'react-dom';

import { groupHeading } from '@/components/GroupSection';
import type { Group } from '@/lib/groups';
import type { PublicId } from '@/types/models';

import { useListNav } from './useHotkeys';
import type { useOpenGroups } from './useOpenGroups';

interface GroupedList<T> {
    /** The lines above the groups. */
    above: Array<{ href: string }>;
    /** The groups, or null for one flat list. */
    groups: Group<T>[] | null;
    rows: T[];
    /** A group shows this many rows first. */
    first: number;
    openGroups: ReturnType<typeof useOpenGroups>;
    hrefOf: (row: T) => string;
}

/** What a list with groups shows, and J, K and Enter through it from top to bottom. */
export function useGroupedList<T>({ above, groups, rows, first, openGroups, hrefOf }: GroupedList<T>) {
    const stops: Array<{ href: string } | { group: PublicId }> = above.map(({ href }) => ({ href }));
    const toRow = (row: T) => ({ href: hrefOf(row) });
    const sections = (groups ?? []).map((group) => {
        const open = openGroups.isOpen(group.id);
        const shown = !open ? [] : openGroups.isWhole(group.id) ? group.items : group.items.slice(0, first);
        const at = stops.length;
        stops.push({ group: group.id }, ...shown.map(toRow));
        return { group, open, rows: shown, at };
    });
    if (!groups) stops.push(...rows.map(toRow));

    const nav = useListNav(
        stops.map((stop) => ('href' in stop ? stop.href : null)),
        (index) => {
            const stop = stops[index];
            if (stop && 'group' in stop) toggle(stop.group);
            else if (stop) router.visit(stop.href);
        },
    );

    function toggle(id: PublicId) {
        flushSync(() => openGroups.setOpen([id], !openGroups.isOpen(id)));
        // Closed from far down, the line would be left above the screen.
        document.getElementById(groupHeading(id))?.scrollIntoView({ block: 'nearest' });
    }

    const firstOpen = sections.find(({ open }) => open)?.group;

    return {
        sections,
        /** The first open group: its table shows the column names for all. */
        firstOpen,
        nav,
        toggle,
        /** For the button that closes or opens all groups. */
        all:
            sections.length > 0
                ? {
                      open: Boolean(firstOpen),
                      onToggle: () =>
                          openGroups.setOpen(
                              sections.map(({ group }) => group.id),
                              !firstOpen,
                          ),
                  }
                : undefined,
    };
}
