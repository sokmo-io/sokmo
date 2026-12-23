import { formatList } from '@/lib/format';
import { searchRows } from '@/lib/siteSearch';
import type { PhpExtension, PhpExtensions } from '@/types/models';

/** The parts of the list, in its order, by what they are for. */
export const extensionGroups: Record<PhpExtension['group'], string> = {
    pictures: 'Pictures',
    documents: 'PDF, Excel and other files',
    databases: 'Databases and search',
    cache: 'Cache and smaller data',
    queues: 'Queues',
    services: 'Email and other servers',
    data: 'Numbers, texts and codes',
    errors: 'Finding errors',
    basics: 'Basics',
};

export const canChoose = ({ kind }: PhpExtension) => kind === 'optional' || kind === 'temporary';

/** What the app asks for, the site lacks and a person can add. */
export const toAdd = (all: PhpExtensions): string[] =>
    (all.app?.missing ?? []).flatMap(({ id }) => (id && all.list.some((one) => one.id === id) ? [id] : []));

export const failing = (all: PhpExtensions) => all.list.filter((one) => one.failing);

export const called = (all: PhpExtensions, ids: string[]): string[] =>
    ids.map((id) => all.list.find((one) => one.id === id)?.called ?? id);

export interface ExtensionSection {
    key: 'missing' | 'octane' | PhpExtension['group'];
    title: string;
    rows: PhpExtension[];
}

/** First what needs somebody, then the rest by what it is for, and last what nobody can change. */
export function extensionSections(all: PhpExtensions, query = ''): ExtensionSection[] {
    const found = searchRows(all.list, query, (one) => [
        `${one.called} ${one.name}`,
        [one.id, ...one.modules, one.about, extensionGroups[one.group]].join(' '),
    ]);
    const wanted = toAdd(all);
    const urgent = (one: PhpExtension) => one.failing || wanted.includes(one.id);
    const groups = Object.keys(extensionGroups) as PhpExtension['group'][];
    const sections: ExtensionSection[] = [
        { key: 'missing', title: 'Needs a look', rows: found.filter(urgent) },
        ...groups
            .filter((group) => group !== 'basics')
            .map((group) => ({
                key: group,
                title: extensionGroups[group],
                rows: found.filter((one) => canChoose(one) && !urgent(one) && one.group === group),
            })),
        { key: 'octane', title: 'Laravel Octane', rows: found.filter(({ kind }) => kind === 'octane') },
        { key: 'basics', title: 'On every site', rows: found.filter((one) => one.kind === 'needed' && !urgent(one)) },
    ];
    return sections.filter(({ rows }) => rows.length > 0);
}

/** A search for something that is not in the list. */
export function searchNote(all: PhpExtensions, query: string): string | null {
    const typed = query.trim().toLowerCase().replace(/^ext-/, '');
    if (typed.length < 3) return null;
    if ('sqlsrv'.startsWith(typed) || 'pdo_sqlsrv'.startsWith(typed)) {
        return 'Sokmo does not offer sqlsrv. It needs a driver from Microsoft with a licence of its own, which somebody has to accept.';
    }
    const builtIn = all.built_in.filter((name) => name.startsWith(typed));
    if (builtIn.length === 0) return null;
    return `${formatList(builtIn)} ${builtIn.length > 1 ? 'are' : 'is'} part of PHP, so every site has ${builtIn.length > 1 ? 'them' : 'it'}.`;
}

/** Such as "acme/images and 2 more", or null when nobody is known to need it. */
export function neededBy({ needed_by: by, needed_more: more }: PhpExtension): string | null {
    if (by.length === 0) return more > 0 ? `${more} packages` : null;
    const others = by.length - 1 + more;
    return others > 0 ? `${by[0]} and ${others} more` : by[0];
}

/** Why one that the site has cannot go. The temporary ones end by themselves, and the app runs without a failing one. */
export function keeper(all: PhpExtensions, id: string): string | null {
    const one = all.list.find((extension) => extension.id === id);
    if (!one) return null;
    const other = all.list.find((extension) => canChoose(extension) && extension.on && extension.needs.includes(id));
    return other?.called ?? (one.kind === 'temporary' || one.failing ? null : neededBy(one));
}

/** The chosen ones with what they need, without the ones that the site has. */
export function withNeeds(all: PhpExtensions, ids: string[]): PhpExtension[] {
    const chosen = all.list.filter((one) => ids.includes(one.id));
    const needs = chosen.flatMap((one) => one.needs);
    return all.list.filter((one) => canChoose(one) && !one.on && (ids.includes(one.id) || needs.includes(one.id)));
}

/** The times that end later than `until`, counted from `now`. */
export const longerTimes = (until: string, now: number) =>
    TIMES.filter(({ minutes }) => now + minutes * 60_000 > Date.parse(until) + 60_000);

export const TIMES = [
    { minutes: 5, label: '5 min' },
    { minutes: 30, label: '30 min' },
    { minutes: 60, label: '1 hour' },
    { minutes: 240, label: '4 hours' },
    { minutes: 1440, label: '24 hours' },
];
