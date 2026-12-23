/**
 * Colours for one log line: levels, times, URLs, HTTP methods and statuses, durations, `key=value`
 * keys, quoted strings, and the ANSI colours an app prints itself. Pure and cached, so only the
 * rows on screen pay for it, once.
 */
export interface Token {
    text: string;
    /** A Tailwind class, or none for plain text. */
    tone?: string;
}

// Built from the escape character so the pattern holds no raw control character.
const ESC = String.fromCharCode(27);
const ANSI = new RegExp(`${ESC}\\[([\\d;]*)m`, 'g');

const ansiTone: Record<string, string> = {
    '30': 'text-code-muted',
    '31': 'text-danger-fg',
    '32': 'text-success-fg',
    '33': 'text-attention-fg',
    '34': 'text-info-fg',
    '35': 'text-done-fg',
    '36': 'text-accent-fg',
    '37': 'text-code-fg',
    '90': 'text-code-muted',
    '91': 'text-danger-fg',
    '92': 'text-success-fg',
    '93': 'text-attention-fg',
    '94': 'text-info-fg',
    '95': 'text-done-fg',
    '96': 'text-accent-fg',
};

/** Artisan fills its lines with dots up to the width of a terminal, which wraps here. */
const shorten = (text: string) => text.replace(/\.{8,}/g, '…');

/** The text as it is on screen without ANSI colour codes, for search, copy and download. */
export function stripAnsi(text: string): string {
    return shorten(text.includes(`${ESC}[`) ? text.replace(ANSI, '') : text);
}

// One pass over the line; the first group that matches wins, in this order.
const RULES: Array<[RegExp, (match: string, line: string) => string | undefined]> = [
    // What Sokmo's own scripts say, and the two levels of apt.
    [/\[ok\]/y, () => 'text-success-fg font-medium'],
    [/\[info\]/y, () => 'text-info-fg font-medium'],
    [/\[warn\]|^W:(?= )/y, () => 'text-attention-fg font-medium'],
    [/\[(?:err|fail)\]|^E:(?= )/y, () => 'text-danger-fg font-medium'],
    // Not inside a package's name, such as libgpg-error-l10n.
    [/(?<!-)\b(?:ERROR|ERR|FATAL|CRITICAL|PANIC|panicked|Error|error)\b(?!-)/y, () => 'text-danger-fg font-medium'],
    [/(?<!-)\b(?:WARN|WARNING|Warning|warning)\b(?!-)/y, () => 'text-attention-fg font-medium'],
    // What apt does on every line is quiet, so the package stands out.
    [
        /^(?:(?:Get|Hit|Ign):\d+|Setting up|Unpacking|Preparing to unpack|Selecting previously unselected package|Processing triggers for)(?= )|^Removing(?= [\w.+-]+ \(\d)/y,
        () => 'text-code-muted',
    ],
    [/\(\d[\w.:+~-]*\)(?= (?:\.\.\.|over))/y, () => 'text-code-muted'],
    [/\b\d[\d,.]* [kMG]?B\b/y, () => 'text-done-fg'],
    [/\b(?:INFO|NOTICE)\b/y, () => 'text-info-fg'],
    [/\b(?:DEBUG|TRACE)\b|…/y, () => 'text-code-muted'],
    // How each line of Artisan ends.
    [/\bDONE$/y, () => 'text-success-fg'],
    [/\bFAIL$/y, () => 'text-danger-fg font-medium'],
    [/\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}(?:[.,]\d+)?(?:Z|[+-]\d{2}:?\d{2})?/y, () => 'text-code-muted'],
    [/https?:\/\/[^\s"'`<>)\]]+/y, () => 'text-info-fg'],
    [/\b(?:GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS)\b/y, () => 'text-accent-fg font-medium'],
    [
        // An HTTP status only next to a method or `status`, so plain numbers keep their colour.
        /\b[1-5]\d\d\b/y,
        (match, line) =>
            /\b(?:GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS|status|HTTP)\b/.test(line)
                ? match[0] === '5'
                    ? 'text-danger-fg'
                    : match[0] === '4'
                      ? 'text-attention-fg'
                      : match[0] === '2'
                        ? 'text-success-fg'
                        : 'text-info-fg'
                : undefined,
    ],
    [/\b\d+(?:\.\d+)?(?:ms|µs|us|ns|s)\b/y, () => 'text-done-fg'],
    [/[A-Za-z_][\w.-]*(?==)/y, () => 'text-code-muted'],
    [/"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|`[^`]*`/y, () => 'text-success-fg'],
];

function colour(text: string, base: string | undefined, out: Token[]): void {
    let plain = '';
    let at = 0;
    const flush = () => {
        if (plain) out.push(base ? { text: plain, tone: base } : { text: plain });
        plain = '';
    };
    while (at < text.length) {
        // Rules only start at a word boundary or a quote, so most characters skip the regex work.
        const previous = text[at - 1];
        const boundary = at === 0 || !/[\w]/.test(previous);
        let matched = false;
        if (boundary) {
            for (const [rule, tone] of RULES) {
                rule.lastIndex = at;
                const found = rule.exec(text);
                if (!found) continue;
                const cls = tone(found[0], text);
                if (!cls) continue;
                flush();
                out.push({ text: found[0], tone: base ?? cls });
                at += found[0].length;
                matched = true;
                break;
            }
        }
        if (!matched) {
            plain += text[at];
            at++;
        }
    }
    flush();
}

export function tokenize(line: string): Token[] {
    const out: Token[] = [];
    if (!line.includes(`${ESC}[`)) {
        colour(line, undefined, out);
        return out;
    }
    // The app's own colours win over ours inside a coloured span.
    let tone: string | undefined;
    let last = 0;
    for (const match of line.matchAll(ANSI)) {
        colour(line.slice(last, match.index), tone, out);
        last = (match.index ?? 0) + match[0].length;
        const codes = match[1].split(';').filter(Boolean);
        if (codes.length === 0 || codes.includes('0') || codes.includes('39')) tone = undefined;
        for (const code of codes) if (ansiTone[code]) tone = ansiTone[code];
    }
    colour(line.slice(last), tone, out);
    return out;
}

// Bounded, so a long live tail never grows the page's memory without end.
const CACHE_LIMIT = 4000;
const cache = new Map<string, Token[]>();

export function tokensFor(line: string): Token[] {
    const hit = cache.get(line);
    if (hit) return hit;
    const tokens = line.length > 4096 ? [{ text: stripAnsi(line) }] : tokenize(shorten(line));
    if (cache.size >= CACHE_LIMIT) cache.delete(cache.keys().next().value as string);
    cache.set(line, tokens);
    return tokens;
}
