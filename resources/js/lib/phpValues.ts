import type { PhpSettings, PhpUsed, PhpValues } from '@/types/models';

import { formatMemory, formatNumber } from './format';

/** The values that are a number. */
export type PhpNumber = 'memory' | 'processes' | 'upload' | 'seconds' | 'fields';

interface About {
    name: string;
    /** As PHP calls it, for whoever knows the name from there. */
    ini: string;
    unit: string;
    step: number;
}

export const phpNumbers: Record<PhpNumber, About> = {
    memory: { name: 'Memory for one request', ini: 'memory_limit', unit: 'MB', step: 32 },
    processes: { name: 'Processes', ini: 'pm.max_children', unit: '', step: 1 },
    upload: { name: 'Largest upload', ini: 'upload_max_filesize', unit: 'MB', step: 16 },
    seconds: { name: 'Time for one request', ini: 'max_execution_time', unit: 's', step: 10 },
    fields: { name: 'Fields in one form', ini: 'max_input_vars', unit: '', step: 500 },
};
export const START = { name: 'Keep processes ready', ini: 'pm' };
export const startWords = { ready: 'Always', needed: 'When needed' };

const keys = [...(Object.keys(phpNumbers) as PhpNumber[]), 'start'] as const;

export const sayPhp = (key: PhpNumber, value: number) =>
    `${formatNumber(value)}${phpNumbers[key].unit && `\u00A0${phpNumbers[key].unit}`}`;

export const megabytes = (mb: number) => formatMemory(mb * 1024 ** 2);

/** The values that differ between two choices. */
export const phpChanged = (from: PhpSettings, to: PhpSettings) => keys.filter((key) => from[key] !== to[key]);

/** With another value. One that is the default anyway is no choice, so the site follows the default. */
export function withPhp<K extends keyof PhpSettings>(
    settings: PhpSettings,
    key: K,
    value: PhpSettings[K],
    usual: PhpValues['usual'],
): PhpSettings {
    const { [key]: _, ...rest } = settings;
    return value === undefined || value === usual[key] ? (rest as PhpSettings) : { ...rest, [key]: value };
}

/** The next value for − and +, on the steps between the ends. */
export function nextPhp(key: PhpNumber, value: number, up: boolean, [least, most]: [number, number]): number {
    const { step } = phpNumbers[key];
    const next = up ? (Math.floor(value / step) + 1) * step : (Math.ceil(value / step) - 1) * step;
    return Math.max(least, Math.min(most, next));
}

export interface PhpUse {
    memory: number;
    processes: number;
    /** What the site takes when every process needs all it may have, in MiB. */
    most: number;
    /** What all sites of the server have together. */
    room: number;
    /** Below zero when it does not fit. */
    free: number;
    /** It does not fit, and that is what somebody chose: Sokmo's defaults alone are no reason to warn. */
    tooMuch: boolean;
}

/** What a choice can take of the server, or null before the server was read. */
export function phpUse({ usual, memory: server }: PhpValues, chosen: PhpSettings): PhpUse | null {
    if (!server || usual.processes === null) return null;
    const memory = chosen.memory ?? usual.memory;
    const processes = chosen.processes ?? usual.processes;
    const most = memory * processes;
    const room = server.total - server.kept;
    return {
        memory,
        processes,
        most,
        room,
        free: room - most,
        tooMuch: most > room && most > usual.memory * usual.processes,
    };
}

/** The most that was used, in the unit of the value. */
export function phpMost(used: PhpUsed, key: PhpNumber): { value: number; at: string } | null {
    if (key === 'fields') return null;
    const most = used[key];
    if (!most) return null;
    const unit = { memory: 1024 ** 2, upload: 1024 ** 2, seconds: 1000, processes: 1 }[key];
    return { value: most.most / unit, at: most.at };
}

/** How often a request ran into this limit. What happened before the values changed says nothing about them. */
export function phpHit({ used, changed_at }: PhpValues, key: PhpNumber) {
    const hit = key === 'upload' ? undefined : used?.hits[key];
    return hit && (!changed_at || Date.parse(hit.last) > Date.parse(changed_at)) ? hit : null;
}

const better: Record<PhpNumber, number[]> = {
    memory: [128, 192, 256, 384, 512, 768, 1024, 1536, 2048],
    processes: [2, 3, 4, 6, 8, 12, 16, 24, 32, 48, 64],
    upload: [],
    seconds: [30, 60, 120, 300, 600],
    fields: [1000, 2500, 5000, 10_000, 20_000],
};

/** The next sensible value above this one, or null when a bigger number is no answer any more. */
const betterPhp = (key: PhpNumber, value: number, [, most]: [number, number]) =>
    better[key].find((next) => next > value && next <= most) ?? null;

/**
 * What would help a site that ran into this limit, or null when nothing does on this server. More memory for each may
 * mean fewer processes, but never fewer than were busy at once.
 */
export function phpHelp(values: PhpValues, draft: PhpSettings, key: PhpNumber): PhpSettings | null {
    const now = values.chosen[key] ?? values.usual[key];
    const next = now === null ? null : betterPhp(key, now, values.limits[key]);
    if (next === null) return null;
    const use = phpUse(values, { ...draft, [key]: next });
    if (!use?.tooMuch || (key !== 'memory' && key !== 'processes')) return { [key]: next };
    if (key === 'processes') {
        const fit = Math.floor(use.room / use.memory);
        return fit > now! ? { processes: fit } : null;
    }
    const fit = Math.floor(use.room / next);
    return fit >= Math.max(2, values.used?.processes?.most ?? use.processes) ? { memory: next, processes: fit } : null;
}
