import type { LogKind } from '@/types/models';

/** The worst that a line and the journal say about it. */
export function lineKind({ msg, level }: { msg: string; level?: 'warn' | 'err' }): LogKind {
    const kind = level === 'err' ? 'err' : logKind(msg);
    return level === 'warn' && kind !== 'err' ? 'warn' : kind;
}

export function logKind(message: string): LogKind {
    const text = message.replace(/^@\d+ /, '').trim();
    // Laravel's tracing and slog text formats, plus their JSON channels.
    const structured = /(?:^|\s)level=(\w+)|"level"\s*:\s*"(\w+)"/i.exec(text);
    const plain = /^(?:\d{4}-\d\d-\d\dT\S+\s+)?\[?(\w+)\b/.exec(text);
    const name = (structured?.[1] ?? structured?.[2] ?? plain?.[1])?.toLowerCase();
    if (name === 'warn' || name === 'warning') return 'warn';
    if (name === 'error' || name === 'fatal') return 'err';
    if (name === 'info' || name === 'debug' || name === 'trace') return 'info';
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
