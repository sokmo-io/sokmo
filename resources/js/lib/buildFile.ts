import type { Runtime } from '@/types/models';

/** The build workflow that the panel wrote for an app, one for each language that the app can be in. */
export interface BuildFile {
    runtime: Runtime;
    text: string;
}

export const BUILD_FILE = '.github/workflows/sokmo.yml';

/**
 * The file with what the form says now. The panel writes it once, for what it found; the program name
 * and the PHP version can change after that. Empty when the form has no value that can stand in it.
 */
export function buildFileFor(
    files: BuildFile[] | undefined,
    { runtime, binary_name, php_version }: { runtime: Runtime; binary_name: string; php_version?: string | null },
): string {
    const text = files?.find((file) => file.runtime === runtime)?.text ?? '';
    if (runtime === 'php') {
        return /^\d\.\d$/.test(php_version ?? '')
            ? text.replace(/PHP_VERSION: '[\d.]+'/, `PHP_VERSION: '${php_version}'`)
            : '';
    }
    return /^[a-zA-Z0-9_][a-zA-Z0-9_-]{0,63}$/.test(binary_name)
        ? text.replace(/BINARY_NAME: '[^'\n]*'/, `BINARY_NAME: '${binary_name}'`)
        : '';
}

/** GitHub answers a longer address with an error. Its limit was near 6,700 characters in December 2026. */
const LONGEST = 6000;

/**
 * Where GitHub opens its editor for a new file. Nothing is saved there until a person commits it.
 * `filled`: the text is in the address, so there is nothing to paste.
 */
export function newFileOnGitHub(repository: string, branch: string, text: string): { href: string; filled: boolean } {
    const path = [...repository.split('/'), 'new', ...branch.split('/')].map(encodeURIComponent).join('/');
    const empty = `https://github.com/${path}?${new URLSearchParams({ filename: BUILD_FILE })}`;
    const href = `${empty}&${new URLSearchParams({ value: text })}`;
    return text && href.length <= LONGEST ? { href, filled: true } : { href: empty, filled: false };
}

/** One piece of a line of YAML with its colour. */
export interface YamlToken {
    text: string;
    tone?: string;
}

const RULES: Array<[RegExp, string]> = [
    [/\$\{\{.*?\}\}/y, 'text-done-fg'],
    [/"(?:[^"\\]|\\.)*"|'[^']*'/y, 'text-success-fg'],
    [/\$(?:\w+|\{\w+\})/y, 'text-done-fg'],
];

/** The colours of a workflow: comments quiet, names blue, texts green. Good enough for our own files. */
export function yamlTokens(line: string): YamlToken[] {
    const [, indent, dash, rest] = /^(\s*)(- )?(.*)$/.exec(line) ?? ['', '', '', line];
    const out: YamlToken[] = [];
    if (indent) out.push({ text: indent });
    if (dash) out.push({ text: dash, tone: 'text-code-muted' });
    if (rest.startsWith('#')) return [...out, { text: rest, tone: 'text-code-muted' }];
    const key = /^[\w-]+(?=:(?: |$))/.exec(rest)?.[0] ?? '';
    if (key) out.push({ text: key, tone: 'text-info-fg' });
    let plain = '';
    let at = key.length;
    while (at < rest.length) {
        const found = RULES.map(([rule, tone]) => {
            rule.lastIndex = at;
            return { text: rule.exec(rest)?.[0], tone };
        }).find(({ text }) => text);
        if (!found?.text) {
            plain += rest[at++];
            continue;
        }
        if (plain) out.push({ text: plain });
        plain = '';
        out.push({ text: found.text, tone: found.tone });
        at += found.text.length;
    }
    if (plain) out.push({ text: plain });
    return out;
}
