import type { ServerTab } from '@/types/pages';

import type { IconName } from './status';

/*
 * What people call things, for ⌘K. A word finds a page or an action only as the start of one of its
 * words. Names of sites and servers match anywhere, and letter by letter when nothing else does.
 */

/** A part of a site's or a server's page. The label ends where the name begins. */
export interface Part {
    key: string;
    label: string;
    icon: IconName;
    keywords: string;
    /** After `/sites/{id}` or `/servers/{id}`. */
    at: string;
    /** Of a server: only those that have this page. */
    tab?: ServerTab;
    manage?: boolean;
    /** Of a site: only those of this kind. */
    runtime?: string;
}

export const siteParts: Part[] = [
    {
        key: 'deployments',
        label: 'Deployments of',
        icon: 'release',
        keywords: 'deploys releases history',
        at: '/deployments',
    },
    { key: 'logs', label: 'Logs of', icon: 'logs', keywords: 'error exception output', at: '/logs' },
    {
        key: 'domains',
        label: 'Domains and HTTPS of',
        icon: 'domain',
        keywords: 'ssl tls certificate dns alias www redirect',
        at: '/settings',
    },
    {
        key: 'database',
        label: 'Database of',
        icon: 'database',
        keywords: 'postgres postgresql sql mysql mariadb table',
        at: '/database',
    },
    { key: 'queue', label: 'Queue of', icon: 'worker', keywords: 'worker job failed', at: '/queue' },
    { key: 'backups', label: 'Backups of', icon: 'history', keywords: 'restore dump', at: '/backups' },
    {
        key: 'processes',
        label: 'Processes of',
        icon: 'scheduler',
        keywords: 'cron schedule scheduler task daemon',
        at: '#daemons-title',
    },
    {
        key: 'php',
        label: 'PHP of',
        icon: 'php',
        keywords: 'version memory_limit upload timeout processes fpm',
        at: '/php',
        runtime: 'php',
    },
    {
        key: 'protection',
        label: 'Protection of',
        icon: 'security',
        keywords: 'waf firewall rate limit scanner bot attack uploaded files upload',
        at: '/protection',
    },
    {
        key: 'settings',
        label: 'Settings of',
        icon: 'settings',
        keywords: 'delete remove rename port',
        at: '/settings',
    },
];

export const serverParts: Part[] = [
    {
        key: 'health',
        label: 'Health of',
        icon: 'health',
        keywords: 'disk memory ram cpu load space monitoring',
        at: '',
    },
    { key: 'sites', label: 'Sites on', icon: 'site', keywords: 'apps', at: '/sites', tab: 'sites' },
    {
        key: 'databases',
        label: 'Databases on',
        icon: 'database',
        keywords: 'postgres postgresql mysql mariadb sql',
        at: '/databases',
        tab: 'databases',
    },
    {
        key: 'backups',
        label: 'Backups of',
        icon: 'history',
        keywords: 'restore dump',
        at: '/backups',
        tab: 'backups',
    },
    { key: 'access', label: 'SSH access to', icon: 'ssh-key', keywords: 'key keys login', at: '/access' },
    {
        key: 'system',
        label: 'Updates of',
        icon: 'system',
        keywords: 'update upgrade reboot kernel package',
        at: '/updates',
    },
    {
        key: 'server-logs',
        label: 'Logs of',
        icon: 'logs',
        keywords: 'error journal caddy nginx postgresql system agent',
        at: '/logs',
        manage: true,
    },
    {
        key: 'server-settings',
        label: 'Settings of',
        icon: 'settings',
        keywords: 'rename version address',
        at: '/settings',
    },
    {
        key: 'remove',
        label: 'Remove the server',
        icon: 'alert',
        keywords: 'delete',
        at: '/settings#remove-server',
        manage: true,
    },
];

/** One line where Sokmo has no such thing, or does it by itself. */
const help: Array<{ words: string; text: string }> = [
    { words: 'billing invoice payment', text: 'Sokmo has no billing. Your server company sends the bill.' },
    { words: 'ftp sftp', text: 'Sokmo has no FTP. With an SSH key you can sign in to a site instead.' },
    {
        words: 'mysql mariadb',
        text: 'You choose MySQL or MariaDB when you create a site. “Add MySQL or MariaDB” in the menu on the first page of a server installs it before.',
    },
    {
        words: 'redis valkey memcached',
        text: 'Each site can have its own Redis. Open the site, then “Redis” in its menu.',
    },
    { words: 'node nodejs npm', text: 'Sokmo does not run Node apps. It runs Rust, Go and PHP sites.' },
    { words: 'ssl tls https certificate', text: 'Sokmo gets and renews certificates by itself.' },
    { words: 'dns', text: 'A domain needs an A record with the IP address of its server.' },
    {
        words: 'firewall ufw',
        text: 'Sokmo sets up the firewall of each server. It lets in SSH, and HTTP and HTTPS where sites run.',
    },
];

/** Words that say nothing about what is wanted. */
const FILLER = new Set(['a', 'for', 'go', 'my', 'of', 'open', 'the', 'to']);

export function normalise(text: string): string {
    return text.toLowerCase().normalize('NFKD').replace(/\p{M}/gu, '');
}

function split(text: string): string[] {
    return normalise(text)
        .split(/[^\p{L}\p{N}]+/u)
        .filter(Boolean);
}

/** What was typed, as words to look for. */
export function typedWords(query: string): string[] {
    const words = normalise(query).split(/\s+/).filter(Boolean);
    const telling = words.filter((word) => !FILLER.has(word));
    return telling.length > 0 ? telling : words;
}

export interface Vocabulary {
    label: string[];
    extra: string[];
}

export function vocabulary(label: string, extra = ''): Vocabulary {
    return { label: split(label), extra: split(extra) };
}

function scoreOne({ label, extra }: Vocabulary, word: string): number {
    if (label[0] === word) return 5;
    if (label[0]?.startsWith(word)) return 4;
    if (label.includes(word) || extra.includes(word)) return 3;
    return [...label, ...extra].some((known) => known.startsWith(word)) ? 2 : 0;
}

/** How well a typed word names this, 0 for not at all: "sched" finds "schedule", "user" never finds "use". */
export function wordScore(words: Vocabulary, typed: string): number {
    const parts = split(typed);
    if (parts.length === 0) return 0;
    return Math.min(
        ...parts.map((part) => scoreOne(words, part) || (/...s$/.test(part) ? scoreOne(words, part.slice(0, -1)) : 0)),
    );
}

/** In "restart shop", score the action and leave the name for the site or server search. */
export function actionScore(words: Vocabulary, typed: string[], saysKind: (word: string) => boolean) {
    const rest: string[] = [];
    let best = 0;
    for (const word of typed) {
        const found = wordScore(words, word);
        if (found === 0 && !saysKind(word)) rest.push(word);
        best += found;
    }
    return { best, rest };
}

/** How well a typed word fits a name or its address, 0 for not at all. */
export function nameScore(name: string, address: string, typed: string): number {
    const at = name.indexOf(typed);
    if (at === 0) return name === typed ? 5 : 4;
    if (at > 0) return /[\s.\-_/]/.test(name[at - 1]) ? 3 : 2;
    return address.includes(typed) ? 1.5 : 0;
}

/** The characters of `word` in order inside `name`, from the start of a word; null if they aren't all there. */
export function looseHits(name: string, word: string): number[] | null {
    if (word.length < 2) return null;
    const first = name.split('').findIndex((char, i) => char === word[0] && !/[a-z0-9]/.test(name[i - 1] ?? ' '));
    if (first === -1) return null;
    const at = [first];
    for (const char of word.slice(1)) {
        const index = name.indexOf(char, at[at.length - 1] + 1);
        if (index === -1) return null;
        at.push(index);
    }
    // Too scattered to be what was meant.
    return at[at.length - 1] - at[0] > word.length * 3 ? null : at;
}

/** Where the typed words are in a label, for highlighting: at the start of a word before inside one. */
export function hitsIn(label: string, words: string[], loose = false): Set<number> {
    const text = normalise(label);
    const hits = new Set<number>();
    for (const word of words) {
        let at = text.startsWith(word) ? 0 : -1;
        for (let from = text.indexOf(word); at === -1 && from !== -1; from = text.indexOf(word, from + 1)) {
            if (/[^\p{L}\p{N}]/u.test(text[from - 1] ?? ' ')) at = from;
        }
        if (at === -1) at = text.indexOf(word);
        if (at !== -1) for (let i = at; i < at + word.length; i++) hits.add(i);
        else if (loose) looseHits(text, word)?.forEach((i) => hits.add(i));
    }
    return hits;
}

/** The help that fits every typed word, from three letters on. */
export function helpFor(words: string[]): string[] {
    if (words.length === 0) return [];
    return help
        .filter(({ words: known }) => {
            const list = known.split(' ');
            return words.every((word) =>
                list.some((one) => word === one || word === `${one}s` || (word.length >= 3 && one.startsWith(word))),
            );
        })
        .map(({ text }) => text);
}
