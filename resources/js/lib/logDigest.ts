import { goesOn, hasLevel, isSkipped, messageOf, type Message, type Piece } from '@/lib/logMessage';
import { formatClock, formatDate, formatNumber, formatTime, plural, shortSha } from '@/lib/format';
import type { DeploymentRow, LogLine } from '@/types/models';

/*
 * What the lines on a log page have to say together: how many errors and warnings, which of them are the
 * same, and when they came. A line is read once; after that a new line costs only the counting.
 */

interface Reading {
    /** In milliseconds, or NaN without a readable time. */
    at: number;
    goesOn: boolean;
    /** It has a level of its own, so it begins a message. */
    leveled: boolean;
    /** "@2" when it is one of several, or "". */
    worker: string;
    skipped: boolean;
    message?: Message;
}

const readings = new WeakMap<LogLine, Reading>();

function read(line: LogLine): Reading {
    let reading = readings.get(line);
    if (!reading) {
        reading = {
            at: Date.parse(line.t),
            goesOn: goesOn(line.msg),
            leveled: hasLevel(line.msg),
            worker: /^@\d+(?= )/.exec(line.msg)?.[0] ?? '',
            skipped: isSkipped(line.msg),
        };
        if (bad(line) && !reading.goesOn && !reading.skipped) reading.message = messageOf(line);
        readings.set(line, reading);
    }
    return reading;
}

const bad = (line: LogLine): line is LogLine & { kind: 'err' | 'warn' } => line.kind === 'err' || line.kind === 'warn';
const numberAt = (lines: LogLine[], index: number) => lines[index].n ?? index + 1;

/** One error or warning, however often it came. */
export interface LogKindRow {
    key: string;
    level: 'err' | 'warn';
    messages: Message[];
    /** When each of them came, in the order of the log. */
    times: number[];
    /** The numbers of the first and the last line. */
    lines: [first: number, last: number];
    /** Came often, and not at all in a good part of the log before it. */
    news: boolean;
}

export interface LogDigest {
    total: number;
    errors: number;
    warnings: number;
    /** The first and the last time, or null when no line has a readable one. */
    span: [from: number, to: number] | null;
    /** By line: when it came, or when the line before it did. */
    times: number[];
    /** By line: the key of the message it belongs to. */
    owners: (string | null)[];
    /** By line: what the strip counts it as. A line that goes on with another one is not counted again. */
    levels: (Level | null)[];
    /** Errors first, then the ones that came most. */
    kinds: LogKindRow[];
}

export type Level = 'err' | 'warn' | 'other';

/** Fewer than this is no pattern. */
const OFTEN = 5;
/** So much of the log has to be there without the message before it counts as new. */
const QUIET_MS = 60_000;
const QUIET_SHARE = 0.1;
const QUIET_LINES = 20;

/** The first line of a Rust panic only says where. What happened is on the next one. */
const PANIC = /panicked at .{1,300}:$/;

export function digestOf(lines: LogLine[]): LogDigest {
    const times: number[] = [];
    const owners: (string | null)[] = [];
    const levels: (Level | null)[] = [];
    const kinds = new Map<string, LogKindRow & { index: number }>();
    let [errors, warnings, from, to, at] = [0, 0, Infinity, -Infinity, NaN];
    // Each worker writes its own messages, and their lines stand between each other.
    const open = new Map<string, { owner: string | null; panicked: boolean }>();
    for (const [index, line] of lines.entries()) {
        const reading = read(line);
        if (!Number.isNaN(reading.at)) {
            at = reading.at;
            if (at < from) from = at;
            if (at > to) to = at;
        }
        times.push(at);
        const before = open.get(reading.worker);
        if (reading.goesOn || (before?.panicked && !reading.leveled)) {
            if (before) before.panicked = false;
            owners.push(before?.owner ?? null);
            levels.push(null);
            continue;
        }
        const { message } = reading;
        if (!message || !bad(line)) {
            open.delete(reading.worker);
            owners.push(null);
            levels.push(reading.skipped ? null : 'other');
            continue;
        }
        if (line.kind === 'err') errors++;
        else warnings++;
        const owner = message.key;
        open.set(reading.worker, { owner, panicked: PANIC.test(line.msg) });
        owners.push(owner);
        levels.push(line.kind);
        const n = numberAt(lines, index);
        const kind = kinds.get(owner);
        if (kind) {
            kind.messages.push(message);
            kind.times.push(at);
            kind.lines[1] = n;
        } else {
            kinds.set(owner, {
                key: owner,
                level: line.kind,
                messages: [message],
                times: [at],
                lines: [n, n],
                news: false,
                index,
            });
        }
    }
    const span: LogDigest['span'] = from <= to ? [from, to] : null;
    const rows = [...kinds.values()].map(({ index, ...kind }) => {
        const quiet = span ? kind.times[0] - span[0] : 0;
        const news =
            kind.times.length >= OFTEN &&
            index >= QUIET_LINES &&
            quiet >= Math.max(QUIET_MS, span ? (span[1] - span[0]) * QUIET_SHARE : 0);
        return { ...kind, news };
    });
    rows.sort((a, b) => (a.level === b.level ? b.messages.length - a.messages.length : a.level === 'err' ? -1 : 1));
    return { total: lines.length, errors, warnings, span, times, owners, levels, kinds: rows };
}

/** The error that is worth a sentence above everything else. */
export const newError = (digest: LogDigest) => digest.kinds.find((kind) => kind.level === 'err' && kind.news) ?? null;

// ---------------------------------------------------------------- in words

/** Writes a moment of the log: with seconds when asked, and with the day when the log has more than one. */
export function clockOf(span: LogDigest['span'], seconds = false): (at: number) => string {
    const days = span && new Date(span[0]).toDateString() !== new Date(span[1]).toDateString();
    return (at) => {
        const iso = new Date(at).toISOString();
        const time = seconds ? formatClock(iso) : formatTime(iso);
        return days ? `${formatDate(iso)} ${time}` : time;
    };
}

/** "the last 2,000 lines, from 13:08": what every count here is about. */
export function countedOver({ total, span }: LogDigest): string {
    return `the last ${plural(total, 'line')}${span ? `, from ${clockOf(span)(span[0])}` : ''}`;
}

function spoken(ms: number): string {
    const minutes = Math.floor(ms / MINUTE);
    if (minutes < 120) return plural(minutes, 'minute');
    return minutes < 2880 ? plural(Math.floor(minutes / 60), 'hour') : plural(Math.floor(minutes / 1440), 'day');
}

/** A deploy is only worth a word when it was this near. */
const NEAR = 10 * 60_000;

/** What the banner says about an error that is new and came often. It says before, never because. */
export function newsOf(digest: LogDigest, kind: LogKindRow, marks: LogMark[]): { title: string; text: string } {
    const [from, to] = digest.span ?? [NaN, NaN];
    const clock = clockOf(digest.span);
    const first = kind.times[0];
    const last = kind.times[kind.times.length - 1];
    const goesOn = to - last <= Math.max(2 * MINUTE, (to - from) * QUIET_SHARE);
    const deploy = marks.filter(({ at }) => at <= first && first - at <= NEAR).toSorted((a, b) => b.at - a.at)[0];
    const minutes = deploy && Math.max(1, Math.round((first - deploy.at) / MINUTE));
    return {
        title: `One error came ${plural(kind.times.length, 'time')} ${goesOn ? `since ${clock(first)}` : `between ${clock(first)} and ${clock(last)}`}.`,
        text: [
            `It is not in the ${spoken(first - from)} before that.`,
            deploy && `A deploy went live about ${plural(minutes ?? 1, 'minute')} earlier.`,
            `Counted in ${countedOver(digest)}.`,
        ]
            .filter(Boolean)
            .join(' '),
    };
}

// ---------------------------------------------------------------- the parts that differ

export interface ShownPiece {
    text: string;
    /** Not the same in every line of this message. */
    differs: boolean;
}

const amount = (text: string) => (/^\d+(?:,\d{3})*(?:\.\d+)?$/.test(text) ? Number(text.replaceAll(',', '')) : NaN);

function together(values: Set<string>, differs: NonNullable<Piece['differs']>): string {
    const all = [...values];
    if (differs === 'number') {
        const sorted = all.toSorted((a, b) => amount(a) - amount(b));
        if (sorted.every((value) => !Number.isNaN(amount(value))))
            return `${sorted[0]} to ${sorted[sorted.length - 1]}`;
    }
    if (differs === 'address') return plural(all.length, 'address', 'addresses');
    if (differs === 'date') return plural(all.length, 'date');
    if (differs === 'id') return plural(all.length, 'ID');
    return all.length === 2 ? `${all[0]} or ${all[1]}` : `${all[0]} and ${formatNumber(all.length - 1)} more`;
}

/** The message as one text for all of its lines. */
export function shownMessage(messages: Message[]): ShownPiece[] {
    const [first] = messages;
    return first.pieces.map(({ text, differs }, i) => {
        if (!differs) return { text, differs: false };
        const values = new Set(messages.map((message) => message.pieces[i]?.text ?? text));
        return values.size === 1 ? { text, differs: false } : { text: together(values, differs), differs: true };
    });
}

// ---------------------------------------------------------------- the strip of time

const SECOND = 1000;
const MINUTE = 60 * SECOND;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;
const STEPS = [
    ...[1, 2, 5, 10, 15, 30].map((n) => n * SECOND),
    ...[1, 2, 5, 10, 15, 30].map((n) => n * MINUTE),
    ...[1, 2, 4, 8, 12].map((n) => n * HOUR),
    ...[1, 2, 5, 10, 30, 60, 180, 365].map((n) => n * DAY),
];

export interface StripBar {
    /** When it begins. It is the same bar while the strip moves on. */
    from: number;
    err: number;
    warn: number;
    other: number;
}

export interface LogStrip {
    from: number;
    to: number;
    step: number;
    bars: StripBar[];
}

/** Less than this fits on the screen, or says nothing about when. */
const LEAST_LINES = 20;
const LEAST_BARS = 8;

/** Whether the log is long enough for a summary above it. */
export const isLong = (digest: LogDigest) => digest.total >= LEAST_LINES;

/** The lines by time in at most `most` bars of a round length, or null when they came in one moment. */
export function stripOf({ span, times, levels, total }: LogDigest, most: number): LogStrip | null {
    if (!span || total < LEAST_LINES) return null;
    const count = (step: number) => Math.floor(span[1] / step) - Math.floor(span[0] / step) + 1;
    const step = STEPS.find((step) => count(step) <= most);
    if (!step || count(step) < LEAST_BARS) return null;
    const first = Math.floor(span[0] / step);
    const bars = Array.from({ length: count(step) }, (_, i): StripBar => ({
        from: (first + i) * step,
        err: 0,
        warn: 0,
        other: 0,
    }));
    for (let i = 0; i < times.length; i++) {
        const level = levels[i];
        if (level && !Number.isNaN(times[i])) bars[Math.floor(times[i] / step) - first][level]++;
    }
    return { from: first * step, to: (first + bars.length) * step, step, bars };
}

/** How often in each of `parts` equal parts of the time on show. */
export function whenOf(times: number[], [from, to]: [number, number], parts: number): number[] {
    const counts = Array.from({ length: parts }, () => 0);
    for (const at of times) {
        if (!Number.isNaN(at)) counts[Math.min(parts - 1, Math.floor(((at - from) / (to - from || 1)) * parts))]++;
    }
    return counts;
}

// ---------------------------------------------------------------- a part of the lines

export type LogPart =
    /** From a moment up to another one, which is not in it. */
    { type: 'time'; from: number; to: number } | { type: 'message'; key: string };

/** The numbers of the lines in a part, and how many there are by level. */
export function linesIn(part: LogPart, lines: LogLine[], { times, owners, levels }: LogDigest) {
    const only = new Set<number>();
    const counts = { all: 0, warn: 0, err: 0 };
    for (let i = 0; i < times.length; i++) {
        const inside = part.type === 'message' ? owners[i] === part.key : times[i] >= part.from && times[i] < part.to;
        if (!inside) continue;
        only.add(numberAt(lines, i));
        counts.all++;
        const level = levels[i];
        if (level === 'warn' || level === 'err') counts[level]++;
    }
    return { only, counts };
}

// ---------------------------------------------------------------- deploys

export interface LogMark {
    at: number;
    sha: string;
}

type Deploy = Pick<DeploymentRow, 'sha' | 'live_at'>;

/** When the deploys that the page knows went live. */
export function deployMarks(deployments: Deploy[]): LogMark[] {
    return deployments.flatMap(({ sha, live_at }) =>
        live_at ? [{ at: Date.parse(live_at), sha: shortSha(sha) }] : [],
    );
}

/** The marks inside the strip, the newest of two that would lie on each other. `least` is a share of its width. */
export function marksIn(marks: LogMark[], { from, to }: LogStrip, least: number): LogMark[] {
    const kept: LogMark[] = [];
    for (const mark of marks.toSorted((a, b) => b.at - a.at)) {
        if (mark.at < from || mark.at >= to) continue;
        if (kept.every(({ at }) => at - mark.at >= least * (to - from))) kept.push(mark);
    }
    return kept;
}
