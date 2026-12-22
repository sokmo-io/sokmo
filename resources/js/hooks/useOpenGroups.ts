import { useState } from 'react';

import type { PublicId } from '@/types/models';

type Choices = Readonly<Record<PublicId, boolean>>;

const KEY = 'sokmo:sites-groups';
/** Groups that are gone leave their choice behind, so only the newest are kept. */
const KEPT = 200;

function saved(): Choices {
    if (typeof window === 'undefined') return {};
    try {
        const value: unknown = JSON.parse(window.localStorage.getItem(KEY) ?? '{}');
        return value && typeof value === 'object' ? (value as Choices) : {};
    } catch {
        return {};
    }
}

function save(choices: Choices) {
    try {
        window.localStorage.setItem(KEY, JSON.stringify(choices));
    } catch {
        // Then the choice lasts as long as the page.
    }
}

function withChoice(choices: Choices, ids: PublicId[], open: boolean): Choices {
    const others = Object.entries(choices).filter(([id]) => !ids.includes(id));
    return Object.fromEntries([...others, ...ids.map((id) => [id, open] as const)].slice(-KEPT));
}

/** Groups that show all their rows, until the tab closes: coming back to a place far down needs them. */
const whole = new Set<string>();

/**
 * Which groups of the list are open. A person's choice wins over `startOpen` and stays on this device.
 * While the list is filtered every group is open, and closing one lasts until `filter` changes.
 */
export function useOpenGroups(startOpen: boolean, filter: string | null) {
    const [choices, setChoices] = useState(saved);
    const [filtered, setFiltered] = useState<{ filter: string | null; choices: Choices }>({ filter, choices: {} });
    const [, setWhole] = useState(0);
    const now = filter === null ? choices : filtered.filter === filter ? filtered.choices : {};

    return {
        isOpen: (id: PublicId) => now[id] ?? (filter !== null || startOpen),
        setOpen(ids: PublicId[], open: boolean) {
            const next = withChoice(now, ids, open);
            if (filter !== null) {
                setFiltered({ filter, choices: next });
                return;
            }
            setChoices(next);
            save(next);
        },
        isWhole: (id: PublicId) => whole.has(`${id} ${filter}`),
        showWhole(id: PublicId) {
            whole.add(`${id} ${filter}`);
            setWhole(whole.size);
        },
    };
}
