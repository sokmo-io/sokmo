/*
 * Reads a pasted .env. Everything it says about the text names a key or a line
 * number, never a value: the text can hold passwords.
 */

export interface EnvEntry {
    key: string;
    value: string;
    /** The app fills in ${OTHER_KEY}; any other dollar sign is just that. */
    expand: boolean;
    line: number;
}

export interface EnvProblem {
    line: number;
    key?: string;
    message: string;
}

export interface EnvFile {
    /** One per key, in the order of the text; the last value of a repeated key wins. */
    entries: EnvEntry[];
    /** Lines that were left out. */
    problems: EnvProblem[];
    /** Keys without a value, such as `REDIS_PASSWORD=`. */
    empty: string[];
    /** Keys that were in the text more than once, with the line that counts. */
    repeated: Array<{ key: string; line: number }>;
}

/** The server's limits. */
export const MAX_KEY = 128;
const MAX_VALUE = 4096;

const reference = /\$\{[^}\n]*\}/g;
const plainReference = /^\$\{[A-Za-z_][A-Za-z0-9_]*\}$/;
// eslint-disable-next-line no-control-regex
const unwritable = /[\x00\x0b\x0c\r\x85\u2028\u2029]/;

const escapes: Record<string, string> = { n: '\n', r: '\r', t: '\t', '"': '"', '\\': '\\', $: '$', "'": "'" };

interface Read {
    value: string;
    /** Where in the value a dollar sign was escaped. */
    escaped: Set<number>;
    /** Single quotes and backticks keep ${…} as it is. */
    literal: boolean;
}

function readQuoted(text: string, start: number): (Read & { end: number }) | null {
    const quote = text[start];
    const literal = quote !== '"';
    const escaped = new Set<number>();
    let value = '';
    for (let at = start + 1; at < text.length; at++) {
        const letter = text[at];
        if (letter === quote) return { value, escaped, literal, end: at + 1 };
        if (letter === '\\' && !literal && at + 1 < text.length) {
            const next = text[++at];
            if (next === '$') escaped.add(value.length);
            value += escapes[next] ?? letter + next;
        } else {
            value += letter;
        }
    }
    return null;
}

/** What the app fills in, such as `${APP_NAME}`. */
function references(read: Read): string[] {
    if (read.literal) return [];
    return [...read.value.matchAll(reference)].filter(({ index }) => !read.escaped.has(index)).map(([name]) => name);
}

function valueProblem(value: string): string | undefined {
    if (value.length > MAX_VALUE) return 'The value is longer than 4,096 characters.';
    if (unwritable.test(value)) return 'The value has a character that .env can’t hold.';
}

function referenceProblem(read: Read, wanted: string[]): string | undefined {
    if (wanted.some((name) => !plainReference.test(name))) return 'Only ${KEY} works here. Write the value itself.';
    if (wanted.length > 0 && wanted.length < [...read.value.matchAll(reference)].length)
        return 'It mixes ${KEY} with an escaped one. Write the value itself.';
}

/** Laravel for Rust reads the first of two lines with a key (`firstCounts`), the others the last. */
export function readEnv(raw: string, firstCounts = false): EnvFile {
    const text = raw.replace(/^\uFEFF/, '').replace(/\r\n?/g, '\n');
    const found = new Map<string, EnvEntry>();
    const empty = new Set<string>();
    const repeated = new Map<string, number>();
    const seen = new Map<string, number>();
    const problems: EnvProblem[] = [];
    let at = 0;
    let line = 1;

    while (at < text.length) {
        const newline = text.indexOf('\n', at);
        const lineEnd = newline < 0 ? text.length : newline;
        const here = text.slice(at, lineEnd);
        const number = line;
        const next = (end: number) => {
            line += text.slice(at, end).split('\n').length;
            at = end + 1;
        };
        const skip = (message: string, key?: string) => {
            problems.push({ line: number, key, message });
            next(lineEnd);
        };

        if (/^\s*(#|$)/.test(here)) {
            next(lineEnd);
            continue;
        }
        const start = /^\s*(?:export\s+)?([^\s=#'"]+)\s*=[ \t]*/.exec(here);
        if (!start) {
            skip('There is no KEY=value here.');
            continue;
        }
        const key = start[1];
        if (!/^[A-Z_][A-Z0-9_]*$/.test(key) || key.length > MAX_KEY) {
            // What is not a key could be part of a secret, so it is not repeated.
            skip('Use capital letters, digits and underscores for the key.');
            continue;
        }

        const from = at + start[0].length;
        let read: Read;
        let end = lineEnd;
        if (`"'\``.includes(text[from] ?? ' ')) {
            const quoted = readQuoted(text, from);
            if (!quoted) {
                skip('The quote that opens here is never closed.', key);
                continue;
            }
            const after = text.indexOf('\n', quoted.end);
            end = after < 0 ? text.length : after;
            if (!/^\s*(#|$)/.test(text.slice(quoted.end, end))) {
                skip('There is something after the closing quote.', key);
                continue;
            }
            read = quoted;
        } else {
            const value = text
                .slice(from, lineEnd)
                .replace(/(^|\s)#.*$/, '')
                .trim();
            read = { value, escaped: new Set(), literal: false };
        }

        const earlier = seen.get(key);
        if (earlier) repeated.set(key, firstCounts ? earlier : number);
        if (earlier && firstCounts) {
            next(end);
            continue;
        }
        found.delete(key);
        empty.delete(key);
        // "\r\n" inside double quotes is one new line.
        const value = read.value.replace(/\r\n/g, '\n');
        seen.set(key, number);
        const wanted = references(read);
        const problem =
            valueProblem(value) ??
            referenceProblem(read, wanted) ??
            (firstCounts && wanted.some((name) => repeated.has(name.slice(2, -1)))
                ? 'It uses a key that is there more than once. Write the value itself.'
                : undefined);
        if (problem) problems.push({ line: number, key, message: problem });
        else if (!value.trim()) empty.add(key);
        else found.set(key, { key, value: value.trim(), expand: wanted.length > 0, line: number });
        next(end);
    }

    return {
        entries: [...found.values()],
        problems,
        empty: [...empty],
        repeated: [...repeated].map(([key, line]) => ({ key, line })),
    };
}

/** Whether pasted text is several lines of a .env rather than one key or value. */
export function looksLikeEnv(text: string): boolean {
    return text.includes('\n') && readEnv(text).entries.length > 1;
}
