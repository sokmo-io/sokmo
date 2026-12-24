import type { ReactNode } from 'react';

import { Icon, type IconSource } from '@/components/Icon';
import { Check, User } from '@/components/icons';
import { Time } from '@/components/Time';
import { useNow } from '@/hooks/useNow';
import { cn } from '@/lib/cn';
import { formatAbsolute, formatDayName, pluralWord } from '@/lib/format';
import { nameParts, type Say } from '@/lib/security';
import type { SecuritySeen, SecuritySource, SecurityStanding } from '@/types/security';

const ticks: Record<SecurityStanding, string> = {
    fine: 'bg-success-muted text-success-fg',
    look: 'bg-attention-muted text-attention-fg',
    accepted: 'bg-raised text-fg-2 shadow-[inset_0_0_0_1px_var(--s-line-strong)]',
    not_read: 'text-fg-muted shadow-[inset_0_0_0_1px_var(--s-line-strong)]',
    does_not_apply: 'text-fg-subtle',
};

/** The state of a check or of a group: a tick, a mark, a person who accepted it, or a dash. */
export function Tick({ state, small = false }: { state: SecurityStanding; small?: boolean }) {
    return (
        <span
            aria-hidden="true"
            className={cn(
                'grid shrink-0 place-items-center rounded-full',
                small ? 'size-4' : 'size-[18px]',
                ticks[state],
            )}
        >
            {state === 'fine' ? (
                <Check size={10} strokeWidth={2} />
            ) : state === 'accepted' ? (
                <User size={10} />
            ) : (
                <svg viewBox="0 0 10 10" width="10" height="10" focusable="false">
                    {state === 'look' ? (
                        <>
                            <path d="M5 1.6v3.9" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" />
                            <circle cx="5" cy="8" r="1" fill="currentColor" />
                        </>
                    ) : (
                        <path d="M2.5 5h5" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
                    )}
                </svg>
            )}
        </span>
    );
}

/** The one sentence at the top of a security page. */
export function SayLine({ say, children }: { say: Say; children?: ReactNode }) {
    const state = say.tone === 'ok' ? 'fine' : say.tone === 'warn' ? 'look' : 'not_read';
    return (
        <div className="flex min-h-6 items-start gap-2.5 text-[14px] leading-5 text-fg-2">
            <span className="mt-px">
                <Tick state={state} />
            </span>
            <p className="min-w-0 flex-1 text-pretty" role="status">
                <strong className="font-semibold text-fg">{say.strong}</strong> {say.rest}
                {children}
            </p>
        </div>
    );
}

/** The icon of a group in a tile. */
export function GroupTile({ icon, tone = 'warn' }: { icon: IconSource; tone?: 'warn' | 'quiet' | 'accent' }) {
    return (
        <span
            className={cn(
                'grid size-9 shrink-0 place-items-center rounded-lg border',
                tone === 'warn' && 'border-attention-line bg-attention-muted text-attention-fg',
                tone === 'quiet' && 'border-line-strong bg-raised text-fg-2',
                tone === 'accent' && 'border-line-strong bg-raised text-accent-fg',
            )}
        >
            <Icon name={icon} size={18} />
        </span>
    );
}

export function SeenText({ seen, className }: { seen: SecuritySeen; className?: string }) {
    if (seen.at) {
        return (
            <span className={className}>
                <Time at={seen.at} mode="near" prefix={`${seen.text} `} className="whitespace-normal!" />
            </span>
        );
    }
    return <span className={className}>{seen.text}</span>;
}

/** A setting as it stands on the server, with its value marked. */
export function SeenCode({ text }: { text: string }) {
    const cut = Math.max(text.lastIndexOf(' '), text.lastIndexOf('=')) + 1;
    return (
        <code className="font-mono text-[12.5px] leading-[18px] text-fg [overflow-wrap:anywhere]">
            {text.slice(0, cut)}
            <span className="text-attention-fg">{text.slice(cut)}</span>
        </code>
    );
}

/** The day alone, in as few words as it takes. */
export function Day({ at }: { at: string }) {
    const now = useNow(60_000);
    return (
        <time dateTime={at} title={formatAbsolute(at)} suppressHydrationWarning>
            {formatDayName(at, new Date(now))}
        </time>
    );
}

/** Where a check comes from, for a person who wants to read more. */
export function Sources({ sources, className }: { sources: SecuritySource[]; className?: string }) {
    return (
        <p
            className={cn(
                // A finger needs a tall link. The space around it is taken back, so the card looks the same.
                '-my-1 flex flex-wrap items-center gap-x-3 text-[12px] leading-4 text-fg-muted max-lg:-my-3.5 any-pointer-coarse:-my-3.5',
                className,
            )}
        >
            <span>{pluralWord(sources.length, 'Source')}</span>
            {sources.map(({ name, url }) => (
                <a
                    key={url}
                    href={url}
                    target="_blank"
                    rel="noopener noreferrer"
                    className="py-1 underline decoration-line-strong underline-offset-3 hover:text-fg"
                >
                    {name}
                    <span className="sr-only"> (opens in a new tab)</span>
                </a>
            ))}
        </p>
    );
}

/** The name of a server or a site, cut in its middle when it is too long. */
export function MiddleName({ name, className }: { name: string; className?: string }) {
    const [start, end] = nameParts(name);
    return (
        <span title={name} className={cn('flex min-w-0 whitespace-pre', className)}>
            <span className="-my-1 truncate py-1">{start}</span>
            {end && <span className="shrink-0">{end}</span>}
        </span>
    );
}
