import { useLayoutEffect, useRef, useState } from 'react';

import { ChevronRight } from '@/components/icons';
import { cn } from '@/lib/cn';
import { formatClock, plural } from '@/lib/format';
import type { OutputLine } from '@/types/models';

const tones: Record<OutputLine['tone'], string> = {
    step: 'text-code-fg',
    good: 'text-success-fg',
    bad: 'text-danger-fg',
};

/** What the server does, line by line. It is open while the server works, and folds away after that. */
export function OutputLines({
    lines,
    live,
    open: begin = live,
}: {
    lines: OutputLine[];
    live: boolean;
    open?: boolean;
}) {
    const box = useRef<HTMLOListElement>(null);
    const [open, setOpen] = useState(begin);
    const [before, setBefore] = useState(begin);
    if (begin !== before) {
        setBefore(begin);
        setOpen(begin);
    }
    useLayoutEffect(() => {
        if (box.current) box.current.scrollTop = box.current.scrollHeight;
    }, [lines.length, open]);
    return (
        <details open={open} onToggle={(event) => setOpen(event.currentTarget.open)} className="group">
            <summary className="inline-flex min-h-7 cursor-pointer list-none items-center gap-1.5 rounded-md px-1.5 text-xs font-medium text-fg-muted hover:bg-hover hover:text-fg pointer-coarse:min-h-11 [&::-webkit-details-marker]:hidden">
                <ChevronRight size={12} aria-hidden="true" className="ui-chevron shrink-0 group-open:rotate-90" />
                Output
                <span className="nums font-normal text-fg-subtle">({plural(lines.length, 'line')})</span>
            </summary>
            <ol
                ref={box}
                tabIndex={0}
                aria-label="Output"
                className="mt-1.5 max-h-48 overflow-auto overscroll-contain rounded-md bg-code px-3 py-2.5 font-mono text-xs leading-relaxed"
            >
                {lines.map((line, index) => {
                    const now = live && index === lines.length - 1 && line.tone === 'step';
                    return (
                        <li key={index} className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-3">
                            <time dateTime={line.at} className="num text-code-muted">
                                {formatClock(line.at)}
                            </time>
                            <span className={cn('[overflow-wrap:anywhere]', now ? 'text-info-fg' : tones[line.tone])}>
                                {line.text}
                                {now && '…'}
                            </span>
                        </li>
                    );
                })}
            </ol>
        </details>
    );
}
