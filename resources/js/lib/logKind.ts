import type { LogKind } from '@/types/models';

/** The worst that a line and the journal say about it. */
export function lineKind({ msg, level }: { msg: string; level?: 'warn' | 'err' }): LogKind {
    const kind = level === 'err' ? 'err' : logKind(msg);
    return level === 'warn' && kind !== 'err' ? 'warn' : kind;
}

const levels: Record<string, LogKind> = {
    emergency: 'err',
    emerg: 'err',
    alert: 'err',
    critical: 'err',
    crit: 'err',
    fatal: 'err',
    panic: 'err',
    error: 'err',
    warning: 'warn',
    warn: 'warn',
    notice: 'info',
    info: 'info',
    debug: 'info',
    trace: 'info',
};

const DATE = /^\[?\d{4}[-/]\d\d[-/]\d\d[T ]\d\d:\d\d:\d\d[^\s\]]*(?: (?:UTC|GMT|[+-]\d\d:?\d\d))?\]?:?\s+/;
/** What stands before the level: the process and login of PostgreSQL, or the channel of Laravel for PHP. */
const BEFORE = /^(?:\[\d+\] (?:\S{1,80}@\S{1,80} )?|[\w-]{1,40}\.(?=[A-Z]+: ))/;
/** A level is in capitals, or ends with a colon or a bracket. "Alert sent to Ana" begins with a plain word. */
const LEVEL = /^[A-Z]+\b|(?<=^\[?)[A-Za-z]+(?=[\]:])|^(?:error|warn|warning|fatal|info|debug|trace)\b/;
const REQUEST = /^(?:GET|HEAD|POST|PUT|PATCH|DELETE|OPTIONS) \/\S* (\d{3})\b/;

/** What a line says about itself, and only without a level what its words sound like. */
export function logKind(message: string): LogKind {
    const text = message.replace(/^@\d+ /, '').trim();
    // Laravel's tracing and slog text formats, plus their JSON channels.
    const structured = /(?:^|\s)level=(\w+)|"level"\s*:\s*"(\w+)"/i.exec(text);
    const said = text.replace(DATE, '').replace(BEFORE, '');
    const name = structured?.[1] ?? structured?.[2] ?? LEVEL.exec(said)?.[0];
    const kind = name && levels[name.toLowerCase()];
    if (kind) return kind;
    const request = REQUEST.exec(said);
    if (request) return request[1].startsWith('5') ? 'err' : 'info';
    if (
        /\b(?:error|err|fatal|panic|panicked|exception|stack (?:back)?trace)\b|^(?:goroutine \d+ |at |#?\d+: |.*\.(?:go|rs):\d+)/i.test(
            text,
        )
    ) {
        return 'err';
    }
    if (/\bwarn(?:ing)?\b/i.test(text)) return 'warn';
    return 'info';
}
