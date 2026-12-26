import { Link } from '@inertiajs/react';

import { meterTone } from '@/components/Meters';
import { Tip } from '@/components/Tip';
import { cn } from '@/lib/cn';
import { formatNumber, formatPercent, plural } from '@/lib/format';
import type { ServerUsage } from '@/types/pages';

import { Trend } from './Trends';

const parts = [
    ['cpu', 'CPU'],
    ['memory', 'Memory'],
    ['disk', 'Disk'],
] as const;

const mark = {
    ok: 'bg-accent-fg/55',
    neutral: 'bg-accent-fg/55',
    warn: 'z-1 bg-attention-fg',
    bad: 'z-2 bg-danger-fg',
};
const word = { ok: 'text-fg-muted', neutral: 'text-fg-muted', warn: 'text-attention-fg', bad: 'text-danger-fg' };

/** Every server as one mark on the way to full, and the fullest by name. */
export function ServerUsageCard({ servers }: { servers: ServerUsage[] }) {
    const tight = servers.filter((server) =>
        parts.some(([part]) => ['warn', 'bad'].includes(meterTone(server[part]))),
    ).length;
    return (
        <Trend
            id="usage-title"
            icon="gauge"
            title="Server usage"
            range="now"
            figure={tight > 0 ? `${formatNumber(tight)} above 80%` : 'All have room'}
            note={`of ${plural(servers.length, 'server')}`}
        >
            <div className="flex flex-1 flex-col justify-between gap-2.5">
                {parts.map(([part, label]) => {
                    const known = servers
                        .flatMap((server) => {
                            const value = server[part];
                            return typeof value === 'number' ? [{ ...server, value }] : [];
                        })
                        .sort((a, b) => a.value - b.value);
                    const fullest = known.at(-1);
                    return (
                        <div key={part} className="min-w-0">
                            <p className="flex items-baseline justify-between gap-3 text-[12px] leading-5">
                                <span className="shrink-0 text-fg-2">{label}</span>
                                {fullest && (
                                    <Link
                                        href={`/servers/${fullest.id}`}
                                        title={fullest.name}
                                        className="tap-compact min-w-0 text-fg-muted hover:text-fg hover:underline"
                                    >
                                        <span className="nums flex gap-1.5">
                                            <span className="truncate">{fullest.name}</span>
                                            <span className={cn('shrink-0', word[meterTone(fullest.value)])}>
                                                {formatPercent(fullest.value)}
                                            </span>
                                        </span>
                                    </Link>
                                )}
                            </p>
                            <div aria-hidden="true" className="relative mx-0.5 h-3.5">
                                <i className="absolute -inset-x-0.5 top-1/2 h-px bg-line-strong/60" />
                                {known.map((server) => (
                                    <Tip key={server.id} text={`${server.name}: ${formatPercent(server.value)}`}>
                                        <span
                                            tabIndex={-1}
                                            className={cn(
                                                'absolute inset-y-0 w-1 -translate-x-1/2 rounded-[2px] before:absolute before:-inset-x-1 before:inset-y-0',
                                                mark[meterTone(server.value)],
                                            )}
                                            style={{ left: `${Math.min(server.value, 100)}%` }}
                                        />
                                    </Tip>
                                ))}
                            </div>
                        </div>
                    );
                })}
                <div aria-hidden="true" className="nums flex justify-between text-[11px] leading-3.5 text-fg-subtle">
                    <span>0%</span>
                    <span>50%</span>
                    <span>100%</span>
                </div>
            </div>
        </Trend>
    );
}
