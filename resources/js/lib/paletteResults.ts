import type { IconSource } from '@/components/Icon';
import type { FleetCounts } from '@/hooks/useFleetCounts';
import type { PublicId } from '@/types/models';
import type { PaletteServer, PaletteSite } from '@/types/shared';

import {
    actionScore,
    helpFor,
    hitsIn,
    looseHits,
    nameScore,
    normalise,
    typedWords,
    vocabulary,
    wordScore,
    type Vocabulary,
} from './paletteWords';
import type { Tone } from './status';

type Group =
    | 'Recent'
    | 'Needs a look'
    | 'Go to'
    | 'Sites'
    | 'Servers'
    | 'Actions'
    | 'Which site?'
    | 'Which server?'
    | 'Nothing found';

export interface Command {
    id: string;
    group: Group;
    label: string;
    /** Shown after the label, e.g. the server a site runs on. */
    hint?: string;
    icon?: IconSource;
    /** A status glyph instead of an icon. */
    tone?: Tone;
    /** Extra words that should find it, e.g. "home dashboard" for Overview. */
    keywords?: string;
    /** The G-then-X key or single key that does the same thing. */
    shortcut?: string;
    /** A site row: ⌘↵, ⌥↵ and ⇧↵ act on it. */
    site?: PaletteSite;
    /** Only listed once something is typed. */
    typedOnly?: boolean;
    /** It stays open and asks which site or server this is for. */
    asks?: string;
    run: () => void;
}

/** One thing to do or see, on each site or on each server. */
export interface PerItem {
    key: string;
    kind: 'site' | 'server';
    group: 'Go to' | 'Actions';
    /** "Restart the worker of": the name follows. */
    label: string;
    icon?: IconSource;
    words: Vocabulary;
    /** How many have it. */
    count: number;
    who?: 'manage' | 'deploy';
    /** Its row for one of them. Made when it is shown: with 400 sites there would be thousands. */
    row: (id: PublicId) => Command | undefined;
}

export interface Recent {
    key: string;
    label: string;
    hint?: string;
    href: string;
    kind: 'site' | 'server' | 'deployment';
    tone?: Tone;
}

/** A page, an action, a site or a server, ready to compare with what is typed. */
interface Searchable {
    command: Command;
    words: Vocabulary;
    /** Of a site or a server. */
    named?: { id: PublicId; name: string; address: string };
}

const groupOrder: Group[] = ['Recent', 'Needs a look', 'Go to', 'Sites', 'Servers', 'Actions'];
/** With nothing typed, a long list of sites would bury the rest. */
const IDLE_LIMIT = 5;
/** Up to here each site gets its own row. With more, a row asks which one. */
const FEW = 5;
/** The visited sites under a row that asks. */
const VISITED = 3;

export function searchable(
    list: Command[],
    sites: Map<PublicId, PaletteSite>,
    servers: Map<PublicId, PaletteServer>,
): Searchable[] {
    return list.map((command) => {
        const id =
            command.group === 'Sites' || command.group === 'Servers'
                ? command.id.slice(command.id.indexOf('-') + 1)
                : null;
        const address = (id && (sites.get(id)?.domain ?? servers.get(id)?.ip_address)) || '';
        return {
            command,
            // Of a site or a server, the words around the name count, not those in it.
            words: vocabulary(id ? '' : command.label, `${id ? '' : (command.hint ?? '')} ${command.keywords ?? ''}`),
            named: id ? { id, name: normalise(command.label), address: normalise(address) } : undefined,
        };
    });
}

interface Search {
    commands: Searchable[];
    perItem: PerItem[];
    recents: Recent[];
    asking?: string;
    query: string;
    manage: boolean;
    deploy: boolean;
    loaded: boolean;
    loading: boolean;
    fleet: Pick<FleetCounts, 'sites' | 'servers' | 'down' | 'deploying' | 'serversFailed' | 'serversUnreachable'>;
    visit: (href: string) => void;
}

export function paletteResults(search: Search) {
    const { recents, asking, query, manage, deploy, loaded, loading, fleet, visit } = search;
    const allowed = ({ command: { id } }: Searchable) => {
        return manage || !['new-server', 'new-site', 'new-token', 'add-channel', 'invite'].includes(id);
    };
    const may = ({ who }: PerItem) => !who || (who === 'manage' ? manage : deploy);
    const commands = search.commands.filter(allowed);
    const perItem = search.perItem.filter(may);
    const asked = asking ? perItem.find(({ key }) => key === asking) : undefined;
    const typed = query.trim();
    const words = typedWords(typed);
    const items = {
        site: commands.filter(({ command }) => command.group === 'Sites'),
        server: commands.filter(({ command }) => command.group === 'Servers'),
    };
    // Every page and action of a kind asks for the same names.
    const calls = new Map<string, ReturnType<typeof called>>();
    const calledOnce = (kind: PerItem['kind'], typed: string[], loose: boolean) => {
        const key = [kind, loose, ...typed].join(' ');
        let found = calls.get(key);
        if (!found) calls.set(key, (found = called(items[kind], typed, loose)));
        return found;
    };
    /** "server backups": the word says which kind, unless something is called that. */
    const saysKind = (kind: PerItem['kind'], word: string) =>
        (word === kind || word === `${kind}s`) && calledOnce(kind, [word], false).length === 0;
    const visited = (kind: PerItem['kind']) =>
        recents.filter((item) => item.kind === kind).map((item) => item.key.slice(kind.length + 1));

    if (asked) return choicesFor(asked, items[asked.kind], words, visited(asked.kind));

    const hits = new Map<string, Set<number>>();
    const matched: Match[] = [];
    const add = (command: Command, best: number, loose = false) => {
        matched.push({ command, best });
        if (words.length > 0) hits.set(command.id, hitsIn(command.label, words, loose));
    };

    for (const entry of commands) {
        const best = score(entry, words);
        if (best !== null) add(entry.command, best);
    }

    const addPerItem = (loose: boolean) => {
        for (const entry of perItem) {
            const { best, rest } = actionScore(entry.words, words, (word) => saysKind(entry.kind, word));
            if (best === 0) continue;
            if (rest.length > 0) {
                let shown = 0;
                for (const { id, best: name } of calledOnce(entry.kind, rest, loose)) {
                    const row = entry.row(id);
                    if (!row) continue;
                    add(row, best + name, loose);
                    if (++shown === FEW) break;
                }
            } else if (entry.count <= FEW) {
                for (const { named } of items[entry.kind]) {
                    const row = named && entry.row(named.id);
                    if (row) add(row, best);
                }
            } else {
                add(
                    {
                        id: `asks-${entry.key}`,
                        group: entry.group,
                        label: `${entry.label}…`,
                        hint: entry.kind === 'site' ? 'choose a site' : 'choose a server',
                        icon: entry.icon,
                        asks: entry.key,
                        run: () => {},
                    },
                    best,
                );
                for (const id of visited(entry.kind).slice(0, VISITED)) {
                    const row = entry.row(id);
                    if (row) add({ ...row, hint: 'opened before' }, best - 0.5);
                }
            }
        }
    };

    // The one site or server that is meant: also what can be done with it.
    const addForOnlyMatch = () => {
        if (matched.length !== 1) return;
        const id = commands.find(({ command }) => command === matched[0].command)?.named?.id;
        if (!id) return;
        for (const entry of perItem) {
            const row = entry.row(id);
            if (row) add(row, 0);
        }
    };

    if (words.length > 0) {
        addPerItem(false);
        addForOnlyMatch();
    }
    const help = helpFor(words);
    if (words.length > 0 && matched.length === 0 && help.length === 0) {
        addPerItem(true);
        for (const kind of ['site', 'server'] as const) {
            const plain = new Map(items[kind].map(({ command, named }) => [named?.id, command]));
            for (const { id, best } of calledOnce(kind, words, true)) add(plain.get(id)!, best, true);
        }
    }

    let grouped = sections(matched, words, loading && !typed ? fleet : undefined);
    if (grouped.length === 0 && typed && loaded) {
        grouped = nothingFound(typed, manage, help, visit);
    }
    return { asked, sections: grouped, flat: grouped.flatMap((section) => section.items), hits, help };
}

/** How well a command fits every typed word; null when one of them finds nothing. */
function score({ command, words, named }: Searchable, typed: string[]): number | null {
    if (typed.length === 0) return command.typedOnly ? null : 1;
    // They don't repeat what the full lists show when typing.
    if (command.group === 'Recent' || command.group === 'Needs a look') return null;

    let total = 0;
    for (const word of typed) {
        const found = Math.max(wordScore(words, word), named ? nameScore(named.name, named.address, word) : 0);
        if (found === 0) return null;
        total += found;
    }
    return total;
}

/** The sites or servers with these words in their name, best first. */
function called(items: Searchable[], typed: string[], loose: boolean): Array<{ id: PublicId; best: number }> {
    return items
        .flatMap(({ named }) => {
            if (!named) return [];
            let total = 0;
            for (const word of typed) {
                const found =
                    nameScore(named.name, named.address, word) || (loose && looseHits(named.name, word) ? 0.5 : 0);
                if (found === 0) return [];
                total += found;
            }
            return { id: named.id, best: total };
        })
        .sort((a, b) => b.best - a.best);
}

function choicesFor(asked: PerItem, all: Searchable[], words: string[], visited: PublicId[]) {
    const group = asked.kind === 'site' ? 'Which site?' : 'Which server?';
    let found = called(all, words, false).map(({ id }) => id);
    const loose = found.length === 0;
    if (loose) found = called(all, words, true).map(({ id }) => id);
    const order = words.length > 0 ? found : [...new Set([...visited, ...found])];
    const plain = new Map(all.map(({ command, named }) => [named?.id, command]));
    const choices = order.flatMap((id) => {
        const [row, item] = [asked.row(id), plain.get(id)];
        return row && item ? { ...item, id: `ask-${row.id}`, group, run: row.run } : [];
    }) as Command[];
    const shown = choices.slice(0, 50);
    return {
        asked,
        sections: [{ group: group as Group, items: shown, coming: 0, more: choices.length - shown.length, best: 0 }],
        flat: shown,
        hits: new Map(shown.map((item) => [item.id, hitsIn(item.label, words, loose)])),
        help: [],
    };
}

interface Match {
    command: Command;
    best: number;
}

// Keep room for the idle rows while the sites are on their way, so nothing jumps.
function comingRows(fleet?: Search['fleet']): Partial<Record<Group, number>> {
    if (!fleet) return {};
    const troubled = fleet.down + fleet.serversUnreachable + fleet.serversFailed + fleet.deploying;
    return { 'Needs a look': troubled, Sites: fleet.sites, Servers: fleet.servers ?? 0 };
}

function sections(matched: Match[], words: string[], fleet?: Search['fleet']) {
    const expected = comingRows(fleet);
    const grouped = groupOrder
        .map((group) => {
            const items = matched.filter(({ command }) => command.group === group);
            if (words.length > 0) items.sort((a, b) => b.best - a.best);
            // Idle: recents, then a short "needs a look", then one row per area; long lists wait for typing.
            const limit =
                words.length > 0
                    ? 50
                    : group === 'Go to' || group === 'Recent'
                      ? items.length
                      : group === 'Actions'
                        ? 3
                        : IDLE_LIMIT;
            return {
                group,
                best: items[0]?.best ?? 0,
                items: items.slice(0, limit).map(({ command }) => command),
                coming: Math.min(expected[group] ?? 0, limit),
                more: Math.max((expected[group] ?? items.length) - limit, 0),
            };
        })
        .filter((section) => section.items.length + section.coming > 0);
    if (words.length > 0) grouped.sort((a, b) => b.best - a.best);
    return grouped;
}

function nothingFound(
    typed: string,
    manage: boolean,
    help: string[],
    visit: Search['visit'],
): ReturnType<typeof sections> {
    const domainish = typed.toLowerCase().replace(/\s+/g, '');
    const suggestSite = manage && /^[a-z0-9-]+(?:\.[a-z0-9-]+)+$/.test(typed.toLowerCase());
    const group = help.length > 0 ? 'Go to' : 'Nothing found';
    return [
        {
            group,
            best: 0,
            coming: 0,
            more: 0,
            items: [
                suggestSite
                    ? {
                          id: 'create-site-for',
                          group,
                          label: 'Create a site',
                          run: () => visit(`/sites/create?domain=${encodeURIComponent(domainish)}`),
                      }
                    : {
                          id: 'search-diary-for',
                          group,
                          label: help.length > 0 ? `Search the diary for “${typed}”` : 'Search the diary',
                          icon: 'diary',
                          run: () => visit(`/audit?q=${encodeURIComponent(typed)}`),
                      },
            ],
        },
    ];
}
