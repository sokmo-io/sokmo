import type { ReactNode } from 'react';

import { Shield, ShieldX, Users, X } from '@/components/icons';
import { SiteMark } from '@/components/SiteMark';
import { cn } from '@/lib/cn';
import { formatCompact, formatNumber, plural } from '@/lib/format';
import { NORMAL, WOULD_BE_REFUSED } from '@/lib/protection';
import type { ProtectionMode, Runtime } from '@/types/models';

/** What Protection has to know about a site to draw it. */
export interface DrawnSite {
    name: string;
    runtime: Runtime;
    favicon_url?: string | null;
}

export function ProtectedMark({ site, size }: { site: DrawnSite; size: number }) {
    return <SiteMark site={{ runtime: site.runtime, favicon_url: site.favicon_url ?? undefined }} size={size} />;
}

const box =
    'flex h-[140px] min-w-0 flex-col items-center justify-center gap-[7px] rounded-[11px] border px-1 text-center @min-[540px]:h-[132px] @min-[540px]:rounded-xl @min-[540px]:px-1.5';
const plain = 'border-line-strong bg-raised text-fg-2';
const name =
    'max-w-full truncate text-[12px] leading-[18px] font-medium @min-[540px]:text-[13px] @max-[319px]:text-[11px]';

/** One way between two boxes, with what goes along it. */
function Way({
    className,
    count,
    word,
    stops = false,
}: {
    className: string;
    count?: number | null;
    word?: string;
    /** It ends at the check. */
    stops?: boolean;
}) {
    return (
        <span className="relative">
            <i
                className={cn(
                    'absolute inset-x-0 top-[29px] h-0.5 @min-[540px]:top-[calc(50%+7px)]',
                    stops && 'right-[9px]',
                    className,
                )}
            />
            {word && count !== undefined && count !== null && (
                <span
                    className={cn(
                        'absolute left-0 flex flex-col items-center gap-1.5 whitespace-nowrap',
                        'top-[7px] @min-[540px]:top-auto @min-[540px]:bottom-[calc(50%-3px)] @min-[540px]:flex-row @min-[540px]:items-baseline @min-[540px]:justify-center',
                        stops ? 'right-[18px]' : 'right-0',
                    )}
                >
                    <b
                        className={cn(
                            'num text-[14px] leading-[18px] font-semibold tracking-[-0.01em] text-fg @min-[540px]:text-[16px] @min-[540px]:leading-5 @max-[319px]:text-[12px]',
                            // Its line is shorter there, but the number may stand above the mark too.
                            stops && '@max-[539px]:-mt-[3px] @max-[539px]:-mr-[18px] @max-[539px]:mb-[3px]',
                        )}
                    >
                        {count < 100_000 ? (
                            formatNumber(count)
                        ) : (
                            <>
                                <span className="@max-[539px]:hidden">{formatNumber(count)}</span>
                                <span className="@min-[540px]:hidden">{formatCompact(count)}</span>
                            </>
                        )}
                    </b>
                    <span className="max-w-16 text-center text-[11px] leading-[13px] whitespace-normal text-fg-muted @min-[540px]:max-w-none @min-[540px]:text-[12px] @min-[540px]:leading-4 @min-[540px]:whitespace-nowrap @max-[319px]:max-w-[50px] @max-[319px]:text-[10px]">
                        {word}
                    </span>
                </span>
            )}
            {stops && (
                <span className="absolute top-[30px] right-0 grid size-[18px] -translate-y-1/2 place-items-center rounded-[5px] bg-fg-subtle text-panel @min-[540px]:top-[calc(50%+8px)]">
                    <X size={12} strokeWidth={2} />
                </span>
            )}
        </span>
    );
}

/** Two ways one above the other: what goes through, and what does not. */
const Pair = ({ children }: { children: ReactNode }) => (
    <span className="grid grid-rows-[70px_70px] @min-[540px]:grid-rows-[66px_66px]">{children}</span>
);

interface Counted {
    /** Null when nobody counts it. */
    through?: number | null;
    /** Requests, and no files. Missing before the first count. */
    stopped?: number;
}

const good = 'bg-success-emphasis';
const quiet = 'bg-fg-subtle';
const dashed = 'bg-[repeating-linear-gradient(90deg,var(--color-fg-subtle)_0_7px,transparent_7px_12px)]';

/** What the picture says, for whoever cannot see it. */
function said(mode: ProtectionMode, { through, stopped }: Counted): string {
    if (mode === 'off') return 'All requests reach the app. Nothing is checked.';
    const went =
        typeof through === 'number' && `${plural(through, 'request')} ${mode === 'on' ? 'let through' : NORMAL}`;
    const held =
        stopped !== undefined && `${plural(stopped, 'request')} ${mode === 'on' ? 'refused' : WOULD_BE_REFUSED}`;
    return [went, held].filter(Boolean).join(', ') || 'Nothing is counted yet.';
}

/** Visitors, the check and the app, with what goes through and what is stopped. As wide as its card. */
export function Flow({ site, mode, through, stopped }: { site: DrawnSite; mode: ProtectionMode } & Counted) {
    const off = mode === 'off';
    const on = mode === 'on';
    const Mark = off ? ShieldX : Shield;
    return (
        <div className="@container">
            <p className="sr-only">{said(mode, { through, stopped })}</p>
            <div
                aria-hidden="true"
                className="grid grid-cols-[62px_minmax(0,1fr)_62px_minmax(0,1fr)_62px] px-4 pt-3.5 pb-4 @min-[540px]:grid-cols-[112px_minmax(0,1fr)_112px_minmax(0,1fr)_112px] @min-[540px]:pt-4 @min-[540px]:pb-[18px] @max-[319px]:grid-cols-[52px_minmax(0,1fr)_52px_minmax(0,1fr)_52px] @max-[319px]:px-3"
            >
                <span className={cn(box, plain)}>
                    <Users size={24} />
                    <span className={cn(name, 'text-fg')}>Visitors</span>
                </span>
                {off ? (
                    <Straight />
                ) : (
                    <Pair>
                        <Way className={good} />
                        <Way className={quiet} stops={on} count={on ? stopped : undefined} word="refused" />
                    </Pair>
                )}
                <span
                    className={cn(
                        box,
                        off
                            ? 'border-dashed border-line-strong text-fg-muted'
                            : 'border-accent-line bg-accent-muted text-accent-fg',
                    )}
                >
                    <Mark size={24} />
                    <span className="flex max-w-full flex-col gap-0.5">
                        <span className={cn(name, off ? 'text-fg-muted' : 'text-fg')}>Check</span>
                        <span className="text-[11px] leading-[14px] text-fg-muted @min-[540px]:text-[12px] @min-[540px]:leading-4">
                            {mode === 'watch' ? (
                                <>
                                    counts<span className="@max-[539px]:hidden"> only</span>
                                </>
                            ) : (
                                mode
                            )}
                        </span>
                    </span>
                </span>
                {off ? (
                    <Straight />
                ) : (
                    <Pair>
                        <Way className={good} count={through} word={on ? 'let through' : NORMAL} />
                        {on ? <span /> : <Way className={dashed} count={stopped} word={WOULD_BE_REFUSED} />}
                    </Pair>
                )}
                <span className={cn(box, plain)}>
                    <ProtectedMark site={site} size={26} />
                    <span className={cn(name, 'text-fg')} title={site.name}>
                        {site.name}
                    </span>
                </span>
            </div>
        </div>
    );
}

const Straight = () => <i className={cn('h-0.5 self-center', good)} />;

/** The same in small, for a choice: what happens to one visitor now, and after it. */
export function SmallWay({ site, passes }: { site: DrawnSite; passes: boolean }) {
    const tile = 'grid size-8 shrink-0 place-items-center rounded-lg border';
    const line = cn('h-0.5 min-w-3 flex-1', passes ? good : dashed);
    return (
        <div aria-hidden="true" className="flex items-center">
            <span className={cn(tile, plain)}>
                <Users size={16} />
            </span>
            <i className={line} />
            <span className={cn(tile, passes ? 'border-success-line bg-success-muted text-success-fg' : plain)}>
                <Shield size={16} />
            </span>
            <i className={line} />
            <span className={cn(tile, plain)}>
                <ProtectedMark site={site} size={18} />
            </span>
        </div>
    );
}
