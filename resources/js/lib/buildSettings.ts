import { formatDuration } from '@/lib/format';
import type { BuildCommand, BuildCommandKey, LastBuild, SiteBuild, SiteDetail } from '@/types/models';

import { formatMib } from './build';

export const memorySteps = [400, 500, 600, 700, 800, 900, 1000, 1200, 1500, 2000, 2500, 3000, 4096];

export const commandWords: Record<BuildCommandKey, { name: string; about: string }> = {
    install: { name: 'PHP packages', about: 'From composer.lock.' },
    before_live: { name: 'Before going live', about: 'After the migrations. If it fails, the old release stays.' },
    after_live: { name: 'After going live', about: 'If it fails, the new release stays live.' },
};

/** What somebody changed on the page and did not save yet. */
export interface BuildDraft {
    memory: number;
    commands: Record<BuildCommandKey, string>;
}

const keys = Object.keys(commandWords) as BuildCommandKey[];

export const savedDraft = ({ memory, commands }: SiteBuild): BuildDraft => ({
    memory: memory.limit_mib,
    commands: Object.fromEntries(keys.map((key) => [key, commands[key].value ?? ''])) as BuildDraft['commands'],
});

/** Without a text of its own, a command goes back to what Sokmo suggests. */
const wanted = (text: string, { suggestion }: BuildCommand) => {
    const own = text.trim();
    return own && own !== suggestion ? own : null;
};

/** The settings were read again. What somebody types stays, unless its field is gone with the other place. */
export function keptDraft(draft: BuildDraft, before: SiteBuild, now: SiteBuild): BuildDraft {
    const saved = savedDraft(now);
    if (now.builds_on === before.builds_on && draft.memory !== before.memory.limit_mib) saved.memory = draft.memory;
    for (const key of Object.keys(buildChanges(before, draft)) as (BuildCommandKey | 'memory_mib')[]) {
        if (key === 'memory_mib' || (key === 'install' && now.builds_on !== before.builds_on)) continue;
        saved.commands[key] = draft.commands[key];
    }
    return saved;
}

/** Only what is different goes to the panel. */
export function buildChanges(build: SiteBuild, draft: BuildDraft) {
    const { memory, commands } = build;
    const changes: Partial<Record<BuildCommandKey, string | null>> & { memory_mib?: number | null } = {};
    for (const key of keys) {
        const next = wanted(draft.commands[key], commands[key]);
        if (next !== wanted(commands[key].value ?? '', commands[key])) changes[key] = next;
    }
    if (draft.memory !== memory.limit_mib)
        changes.memory_mib = draft.memory === memory.suggested_mib ? null : draft.memory;
    return changes;
}

const ends: Partial<Record<LastBuild['state'], string>> = {
    failed: 'The last build did not finish.',
    stopped: 'Somebody stopped the last build.',
    running: 'A build is on its way.',
    waiting: 'A build waits for its turn.',
};

/** What the page says first. `bad`: the last build has a problem. */
export function buildSummary(build: SiteBuild, server: string): { text: string; bad: boolean; open: string | null } {
    const last = build.last[0];
    if (build.builds_on === 'github')
        return { text: 'GitHub Actions builds each push, and Sokmo puts the result live.', bad: false, open: null };
    if (!last) return { text: `The next push is the first one that ${server} builds.`, bad: false, open: null };
    const text = ends[last.state];
    if (text) return { text, bad: last.state === 'failed', open: last.deployment_id };
    return {
        text:
            last.total_ms === null
                ? 'The last build finished.'
                : `The last build took ${formatDuration(last.total_ms)}.`,
        bad: false,
        open: null,
    };
}

/** Whether the chosen limit is a problem, in words. */
export function memoryWarning({ memory }: SiteBuild, limit: number, server: string): string | null {
    if (memory.peak_mib !== null && limit <= memory.peak_mib)
        return 'The last builds needed as much. The next one would stop.';
    if (memory.free_mib !== null && limit > memory.free_mib)
        return `More than ${server} has free now. A large build would not fit.`;
    return null;
}

export interface WayStop {
    is: 'code' | 'server' | 'try' | 'site';
    name: string;
    about: string;
    /** The build happens here. */
    builds?: boolean;
}

/** What happens after each push, from the repository to the visitors. */
export function wayOfPush(site: SiteDetail, { builds_on, tries_first, composer }: SiteBuild): WayStop[] {
    const here = builds_on === 'server';
    const server = site.server_name ?? 'The server';
    const live: WayStop = { is: 'site', name: site.domain, about: 'Changes in one step.' };
    return [
        {
            is: 'code',
            name: site.repository ?? 'Your repository',
            about: here ? `Sends the code of ${site.branch ?? 'your branch'}.` : 'Builds it with GitHub Actions.',
            builds: !here,
        },
        {
            is: 'server',
            name: server,
            about: !here
                ? 'Gets the finished release.'
                : composer?.installs_first
                  ? 'Installs Composer once, then builds it.'
                  : 'Builds it, away from the site.',
            builds: here,
        },
        ...(tries_first
            ? [{ is: 'try' as const, name: 'The new release answers first', about: 'Tried beside the live one.' }, live]
            : [
                  live,
                  {
                      is: 'try' as const,
                      name: 'Then the new release is tried',
                      about: 'If it does not answer, the old one comes back.',
                  },
              ]),
    ];
}

/** Why the text is no sign-in for Composer, or null. */
export function authProblem(text: string): string | null {
    if (!text.trim()) return 'Paste the content of your auth.json.';
    try {
        const value: unknown = JSON.parse(text);
        if (value && typeof value === 'object' && !Array.isArray(value) && Object.keys(value).length > 0) return null;
    } catch {
        // Not JSON at all: the same sentence helps.
    }
    return 'This is not the content of an auth.json. It starts with { and ends with }.';
}

/** The two parts of a bar in the chart of the last builds. */
export function buildParts({ steps, total_ms }: LastBuild): { packages: number; other: number } {
    const packages = steps.build_packages ?? 0;
    const known = Object.values(steps).reduce<number>((sum, ms) => sum + (ms ?? 0), 0);
    return { packages, other: Math.max(0, Math.max(total_ms ?? 0, known) - packages) };
}

export const memoryUsed = ({ memory }: SiteBuild) =>
    memory.peak_mib === null ? 'No build was measured yet.' : `The last one used ${formatMib(memory.peak_mib)}`;
