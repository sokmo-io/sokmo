import { stripAnsi } from '@/components/deploy/logTokens';
import type { LogLine } from '@/types/models';

/*
 * What a line of a log says. The text comes from outside, so it is only ever text here, and each pattern
 * reads a line of limited length once.
 */

type Told = Pick<LogLine, 'kind' | 'msg'>;

const sameKeys = new WeakMap<Told, string>();

/** Lines that differ only by their numbers ("try 3 of 15") share a key: the viewer folds a run of them. */
export function sameKey(line: Told): string {
    let key = sameKeys.get(line);
    if (key === undefined) {
        key = `${line.kind}\u0000${line.msg.replace(/^@\d+ |\d+/g, (part) => (part.startsWith('@') ? part : '#'))}`;
        sameKeys.set(line, key);
    }
    return key;
}

/** What can differ in a message that is still the same one. */
type Differs = 'address' | 'date' | 'id' | 'name' | 'number';

export interface Piece {
    text: string;
    differs?: Differs;
}

export interface Message {
    /** The same for every line that says the same. */
    key: string;
    pieces: Piece[];
    /** The part of the app that said it: a module, a logger or the class of an exception. */
    from: string | null;
}

/** The server keeps 2048 bytes of a line. */
const LONGEST = 2048;
/** What tells two messages apart stands at their start. */
const TELLING = 400;

const TIME = String.raw`\d{4}[-/]\d\d[-/]\d\d[T ]\d\d:\d\d:\d\d(?:[.,]\d{1,9})?(?: ?(?:Z|UTC|GMT|[+-]\d\d:?\d\d)(?![A-Za-z\d]))?`;
const LEVEL = '(?:EMERGENCY|EMERG|ALERT|CRITICAL|CRIT|FATAL|PANIC|ERROR|ERR|WARNING|WARN|NOTICE|INFO|LOG|DEBUG|TRACE)';

const time = new RegExp(String.raw`^\[?${TIME}\]?:?\s+`);
/** "production.ERROR: " of Laravel for PHP. */
const channel = new RegExp(String.raw`^[\w-]{1,40}\.${LEVEL}: `);
/** "[1234] app@shop ERROR:  " of PostgreSQL. */
const postgres = new RegExp(String.raw`^\[\d+\] (?:\S{1,80}@\S{1,80} )?(?=${LEVEL}:)`);
const level = new RegExp(
    String.raw`^(?:${LEVEL}(?::\s*|\s+)|\[${LEVEL}\]:?\s*|(?:error|warning|warn|err|fatal): |\[(?:error|warn|crit|alert|emerg)\] )`,
);
/** A small "error: " can also be what a panic says. */
const ownLevel = new RegExp(
    String.raw`^(?:${LEVEL}[:\s]|\[${LEVEL}\]|\{.*"(?:level|level_name|severity)"|(?:.*\s)?(?:level|lvl)=)`,
);
/** "1234#1234: *99 " of Nginx. */
const nginx = /^\d+#\d+: (?:\*\d+ )?/;
const span = /^[\w.-]{1,80}\{[^{}]{0,600}\}:\s?/;
const module = /^([A-Za-z_]\w{0,60}(?:::\w{1,60}){1,12}):\s+/;
const exceptionClass = /"exception":"\[object\] \(([\w\\]{1,200})\(/;
/** "no answer  http.log.error  {…}", as Sokmo writes a line of Caddy. */
const caddy = /^(.{1,400}?) {2}([a-z][\w.]{1,60})(?: {2}\{|$)/;

const PARTS = new RegExp(
    [
        String.raw`(?<![\w.+-])[\w.+-]{1,64}@[\w-]{1,63}(?:\.[\w-]{1,63}){1,5}`,
        String.raw`\b\d{1,3}(?:\.\d{1,3}){3}(?::\d{1,5})?\b`,
        String.raw`\b(?:[0-9a-f]{1,4}:){4,7}(?::?[0-9a-f]{1,4}){1,3}\b`,
        String.raw`\b(?=[a-f:]*\d)[0-9a-f]{1,4}:(?:[0-9a-f]{1,4}:){0,5}(?::[0-9a-f]{1,4}){1,6}\b`,
    ]
        .map((address) => `(${address})`)
        .join('|') +
        String.raw`|(\b${TIME}|\b\d{4}-\d\d-\d\d\b)` +
        String.raw`|(\b[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\b|\b(?=\d*[a-f])(?=[a-f]*\d)[0-9a-f]{7,128}\b|\b0x[0-9a-f]+\b|\b[0-7][0-9A-HJKMNP-TV-Z]{25}\b)` +
        String.raw`|((?<![\w\\])(?:"[^"]{1,80}"|'[^']{1,80}'|${'`[^`]{1,80}`'})(?!\w))` +
        String.raw`|(\d+(?:[.,:]\d+)*)`,
    'g',
);
const kindOfPart: Differs[] = ['address', 'address', 'address', 'address', 'date', 'id', 'name', 'number'];
/** Without a digit, except for a number: those are left to `sameKey`. */
const stands: Record<Differs, string> = {
    address: '\u0001',
    date: '\u0002',
    id: '\u0003',
    name: '\u0004',
    number: '0',
};

function split(text: string): Piece[] {
    const pieces: Piece[] = [];
    let last = 0;
    for (const match of text.matchAll(PARTS)) {
        const at = match.index;
        if (at > last) pieces.push({ text: text.slice(last, at) });
        pieces.push({
            text: match[0],
            differs: kindOfPart[match.findIndex((group, i) => i > 0 && group !== undefined) - 1],
        });
        last = at + match[0].length;
    }
    if (last < text.length) pieces.push({ text: text.slice(last) });
    return pieces;
}

type Fields = Record<string, unknown>;
const isFields = (value: unknown): value is Fields =>
    typeof value === 'object' && value !== null && !Array.isArray(value);
const words = (value: unknown) => (typeof value === 'string' && value.trim() ? value.trim() : null);
const lastName = (name: string) => name.split('\\').findLast(Boolean) ?? name;

function fromJson(text: string): [said: string, from: string | null] | null {
    let line: unknown;
    try {
        line = JSON.parse(text);
    } catch {
        // The server cuts a long line, so the end can be missing.
        const cut = /"(?:message|msg)"\s*:\s*"((?:[^"\\]|\\.){1,1000})/.exec(text);
        return cut && [cut[1].replaceAll('\\"', '"').replaceAll('\\\\', '\\'), null];
    }
    if (!isFields(line)) return null;
    const inside = isFields(line.fields) ? line.fields : {};
    const context = isFields(line.context) ? line.context : {};
    const problem = [line.exception, context.exception, line.error, line.err].find(isFields) ?? {};
    const said = [line.message, line.msg, inside.message, line.event, problem.message].map(words).find(Boolean);
    const why = [line.error, line.err, inside.error, inside.err].map(words).find(Boolean);
    const told = [said, why && !said?.includes(why) ? why : null].filter(Boolean).join(': ');
    const from = [problem.class, line.target, line.logger].map(words).find(Boolean);
    return told ? [told, from ? lastName(from) : null] : null;
}

const quoted = (text: string, field: string) => {
    const found = new RegExp(String.raw`(?:^|\s)(?:${field})=(?:"((?:[^"\\]|\\.)*)"|(\S+))`).exec(text);
    return found && (found[1]?.replaceAll('\\"', '"') ?? found[2]);
};

function said(msg: string): [text: string, from: string | null] {
    const whole = stripAnsi(msg.slice(0, LONGEST))
        .replace(/^@\d+ /, '')
        .trim();
    let text = whole.replace(time, '');
    if (text.startsWith('{')) {
        const json = fromJson(text);
        if (json) return json;
    }
    if (/(?:^|\s)(?:level|lvl)=/.test(text)) {
        const told = quoted(text, 'msg|message');
        const why = quoted(text, 'err|error');
        if (told) return [why ? `${told}: ${why}` : told, null];
    }
    text = text.replace(channel, '').replace(postgres, '').replace(level, '').replace(nginx, '');
    // A line of tracing says inside what it happened, in front of the module.
    for (let i = 0; i < 8 && span.test(text); i++) text = text.replace(span, '');
    let from: string | null = null;
    text = text.trimStart().replace(module, (_, name: string) => {
        from = name;
        return '';
    });
    const server = caddy.exec(text);
    if (server) return [server[1], server[2]];
    const context = text.search(/ \{"[\w-]+":/);
    if (context > 0) {
        const cause = exceptionClass.exec(text.slice(context));
        if (cause) from = lastName(cause[1]);
        text = text.slice(0, context);
    }
    return [text.trim() || whole, from];
}

export function messageOf(line: Told): Message {
    const [text, from] = said(line.msg);
    const pieces = split(text.slice(0, TELLING));
    const msg = pieces.map(({ text, differs }) => (differs ? stands[differs] : text)).join('');
    return { key: sameKey({ kind: line.kind, msg }), pieces, from };
}

const FRAMES = [
    // PHP and the number of a Rust frame.
    /^\s*#\d+[ :]/,
    /^\s+\d+: /,
    /^\s*\d+:\s+(?:0x[0-9a-f]+ - )?[\w<{][^\s]*$/,
    // Rust, JavaScript and Java, with a place in a file.
    /^\s*at \S.*(?:[:(]\d+|\))/,
    // Go: the function with its arguments, and the file below it.
    /^\s*\S+\.go:\d+(?: \+0x[0-9a-f]+)?$/,
    /^[\w./*()[\]-]+\((?:\.\.\.|\{?0x[0-9a-f][^)]*|)\)$/,
    /^\s*(?:\[stacktrace\]|\[previous exception\]|stack (?:back)?trace:|caused by:|goroutine \d+ \[|created by \S|thrown in \S|note: .*backtrace)/i,
    /^\s*"\}/,
    // What is set in below a message belongs to it.
    /^(?:\t| {2,})\S/,
];

/** Whether the line goes on with the message before it, such as one step of a stack trace. */
export function goesOn(msg: string): boolean {
    const text = stripAnsi(msg.slice(0, 400)).replace(/^@\d+ /, '');
    return FRAMES.some((frame) => frame.test(text));
}

/** Whether the line says its level itself, as a logger writes it. */
export function hasLevel(msg: string): boolean {
    const text = stripAnsi(msg.slice(0, 400))
        .replace(/^@\d+ /, '')
        .trim()
        .replace(time, '');
    return ownLevel.test(text) || channel.test(text);
}

/** What the page itself writes where it left lines out. */
export const skippedText = (lines: string) => `… ${lines} skipped here …`;
export const isSkipped = (msg: string) => /^… [\d,]+ lines? skipped here …$/.test(msg);
