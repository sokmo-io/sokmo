import type { PhpMore, PhpSettings, PhpUsed, PhpValues } from '@/types/models';

import { formatMemory, formatNumber } from './format';

/** The values that are a number. */
export type PhpNumber = 'memory' | 'processes' | 'upload' | 'seconds' | 'fields';

export interface About {
    name: string;
    /** As PHP calls it, for whoever knows the name from there. */
    ini: string;
    unit: string;
    step: number;
    /** Set when 0 turns it off, to the number that comes first after that. */
    fromOff?: number;
}

export const phpNumbers: Record<PhpNumber, About> = {
    memory: { name: 'Memory for one request', ini: 'memory_limit', unit: 'MB', step: 32 },
    processes: { name: 'Processes', ini: 'pm.max_children', unit: '', step: 1 },
    upload: { name: 'Largest upload', ini: 'upload_max_filesize', unit: 'MB', step: 16 },
    seconds: { name: 'Time for one request', ini: 'max_execution_time', unit: 's', step: 10 },
    fields: { name: 'Fields in one form', ini: 'max_input_vars', unit: '', step: 500 },
};
/** As in `process_control_timeout` of `ops/templates/site-php-web.conf`. */
export const FINISH_SECONDS = 10;
/** What a reload or a restart of PHP does to its open requests. */
export const phpReload = `Requests may finish for up to ${FINISH_SECONDS} seconds. Longer ones are cut off.`;
export const START = { name: 'Keep processes ready', ini: 'pm' };
export const startWords = { ready: 'Always', needed: 'When needed' };

export const COMMANDS = { name: 'Block system commands', ini: 'disable_functions' };

/** For background work. The first step above Laravel's own 128 MB, after which a worker starts afresh anyway. */
export const jobMemory: About = { name: 'Memory for one job', ini: 'memory_limit', unit: 'MB', step: 64, fromOff: 256 };

/** What an app may give one request by itself. After "Off" comes twice what each request has anyway. */
export const maxMemory = (memory: number, most: number): About => ({
    name: 'Most memory a request may ask for',
    ini: 'max_memory_limit',
    unit: 'MB',
    step: 64,
    fromOff: Math.min(most, memory * 2),
});

export const aboutMore = ({ name, ini, unit, step, from_off }: PhpMore): About => ({
    name,
    ini,
    unit,
    step,
    fromOff: from_off ?? undefined,
});

export const isOff = (about: About, value: number) => value === 0 && about.fromOff !== undefined;

export const sayValue = (about: About, value: number) =>
    isOff(about, value) ? 'Off' : `${formatNumber(value)}${about.unit && `\u00A0${about.unit}`}`;

export const sayPhp = (key: PhpNumber, value: number) => sayValue(phpNumbers[key], value);

export const megabytes = (mb: number) => formatMemory(mb * 1024 ** 2);

/** What differs between two choices, in words. */
export function phpChanges(
    { usual, more }: Pick<PhpValues, 'usual' | 'more'>,
    from: PhpSettings,
    to: PhpSettings,
): Array<{ key: string; name: string; was: string; now: string }> {
    const memory = maxMemory(0, 0);
    const lines: Array<[key: string, name: string, say: (settings: PhpSettings) => string]> = [
        ...(Object.keys(phpNumbers) as PhpNumber[]).map((key): (typeof lines)[number] => [
            key,
            phpNumbers[key].name,
            (settings) => {
                const value = settings[key] ?? usual[key];
                return value === null ? 'Automatic' : sayPhp(key, value);
            },
        ]),
        ['max_memory', memory.name, ({ max_memory }) => sayValue(memory, max_memory ?? 0)],
        ['job_memory', jobMemory.name, ({ job_memory }) => sayValue(jobMemory, job_memory ?? 0)],
        [
            'start',
            START.name,
            (settings) => {
                const start = settings.start ?? usual.start;
                return start ? startWords[start] : 'Automatic';
            },
        ],
        ['block_commands', COMMANDS.name, ({ block_commands }) => (block_commands ? 'On' : 'Off')],
        ...more.map((one): (typeof lines)[number] => [
            one.ini,
            one.name,
            (settings) => {
                const value = settings.more?.[one.ini] ?? one.usual;
                return one.switch ? (value ? 'On' : 'Off') : sayValue(aboutMore(one), value);
            },
        ]),
    ];
    return lines
        .map(([key, name, say]) => ({ key, name, was: say(from), now: say(to) }))
        .filter(({ was, now }) => was !== now);
}

/** A request may never ask for less than it has anyway. */
export function fitPhp(settings: PhpSettings, usual: PhpValues['usual']): PhpSettings {
    const memory = settings.memory ?? usual.memory;
    return settings.max_memory && settings.max_memory < memory ? { ...settings, max_memory: memory } : settings;
}

/** With another of the values that few apps need. */
export function withMore(settings: PhpSettings, { ini, usual }: PhpMore, value: number): PhpSettings {
    const { more, ...rest } = settings;
    const { [ini]: _, ...others } = more ?? {};
    const all = value === usual ? others : { ...others, [ini]: value };
    return Object.keys(all).length > 0 ? { ...rest, more: all } : rest;
}

/** With another value. One that is the default anyway is no choice, so the site follows the default. */
export function withPhp<K extends keyof PhpSettings>(
    settings: PhpSettings,
    key: K,
    value: PhpSettings[K],
    usual: PhpValues['usual'],
): PhpSettings {
    const { [key]: _, ...rest } = settings;
    const standard = key in usual ? usual[key as keyof typeof usual] : undefined;
    return fitPhp(value === undefined || value === standard ? rest : { ...rest, [key]: value }, usual);
}

/** The next value for − and +, on the steps between the ends. */
export function nextPhp(about: About, value: number, up: boolean, [least, most]: [number, number]): number {
    const { step, fromOff } = about;
    if (fromOff !== undefined && (up ? value === 0 : value <= least)) return up ? fromOff : 0;
    const next = up ? (Math.floor(value / step) + 1) * step : (Math.ceil(value / step) - 1) * step;
    return Math.max(least, Math.min(most, next));
}

export interface PhpUse {
    /** The most that one request can get. */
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
    /** The app gave a page more than this, and nothing stops it from doing so again. */
    open: boolean;
}

/** What a choice can take of the server, or null before the server was read. */
export function phpUse(values: PhpValues, chosen: PhpSettings): PhpUse | null {
    const { usual, memory: server } = values;
    if (!server || usual.processes === null) return null;
    const hard = values.max_memory_since ? 0 : (chosen.max_memory ?? 0);
    const memory = Math.max(chosen.memory ?? usual.memory, hard);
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
        open: !hard && (phpRaised(values)?.value ?? 0) > memory,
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
    const fit = Math.floor(use.room / use.memory);
    return fit >= Math.max(2, values.used?.processes?.most ?? use.processes) ? { memory: next, processes: fit } : null;
}

/** What the largest page took when the app gave it more than its limit, in MB. Only the app itself can do that. */
export function phpRaised({ used, chosen, usual, changed_at }: PhpValues): { value: number; at: string } | null {
    const most = used && phpMost(used, 'memory');
    if (!most || most.value <= (chosen.memory ?? usual.memory)) return null;
    return !changed_at || Date.parse(most.at) > Date.parse(changed_at) ? most : null;
}

/** What apps ask for when they raise their own limit. */
const ASKED = [256, 512, 1024, 2048, 4096];

/**
 * A limit with room for the largest page, or null when none fits this server. It is also the normal limit: PHP gives
 * nothing at all to an app that asks for more than the most, so only the normal limit is sure to be there.
 */
export function phpCap(values: PhpValues, draft: PhpSettings): PhpSettings | null {
    const raised = phpRaised(values);
    const cap = raised && ASKED.find((next) => next >= raised.value * 1.1);
    if (!cap || cap > values.limits.memory[1]) return null;
    const both = { memory: cap, max_memory: cap };
    const use = phpUse(values, { ...draft, ...both });
    if (!use?.tooMuch) return both;
    const fit = Math.floor(use.room / use.memory);
    return fit >= Math.max(2, values.used?.processes?.most ?? use.processes) ? { ...both, processes: fit } : null;
}

/** The largest page, when a choice has no room for it. An app without a hard limit raises its own as before. */
export function phpTooSmall(values: PhpValues, draft: PhpSettings): number | null {
    const most = values.used && phpMost(values.used, 'memory');
    const hard = values.max_memory_since ? undefined : draft.max_memory;
    if (!most || (!hard && phpRaised(values))) return null;
    return most.value > (hard ?? draft.memory ?? values.usual.memory) ? most.value : null;
}
