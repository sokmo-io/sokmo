import type { CSSProperties } from 'react';

import { StatusMark } from '@/components/StatusLed';
import { cn } from '@/lib/cn';
import { memoryLayers, type MemoryLayer } from '@/lib/databasePrograms';
import { formatGigabytes as gigabytes } from '@/lib/format';
import type { ServerMemory } from '@/types/pages';

/** PostgreSQL is grey and what came beside it green, so the new one stands out. */
const looks: Record<MemoryLayer['key'], { all: string; now?: string }> = {
    kept: { all: 'php-kept ring-1 ring-inset ring-line-strong/60' },
    postgresql: { all: 'bg-cell-neutral/45', now: 'bg-cell-neutral' },
    mysql: { all: 'bg-cell-quiet', now: 'bg-cell-ok' },
    mariadb: { all: 'bg-cell-quiet', now: 'bg-cell-ok' },
    free: { all: '' },
};

const share = ({ now, mb }: MemoryLayer) => (now ? Math.min(100, (now / mb) * 100) : 0);

/** The one number that matters: what is left when everything on the server is busy. */
export function MemoryLeft({ memory, className }: { memory: ServerMemory; className?: string }) {
    const { free } = memoryLayers(memory);
    const short = free < 0;
    return (
        <p className={cn('flex flex-wrap items-baseline gap-x-2.5', className)}>
            <b className="nums text-[20px] leading-7 font-semibold tracking-[-0.03em] text-fg">
                {gigabytes(Math.abs(free))}
            </b>
            <span className="flex items-center gap-1.5 text-[12.5px] leading-[18px] text-fg-muted">
                <StatusMark tone={short ? 'warn' : 'ok'} size={9} />
                {short ? 'too little when all are busy' : 'stays free when all are busy'}
            </span>
        </p>
    );
}

/** The memory of a server, standing, with a name beside each part. */
export function MemoryTower({ memory, className }: { memory: ServerMemory; className?: string }) {
    const { layers } = memoryLayers(memory);
    return (
        <ul
            aria-label={`${gigabytes(memory.total)} of memory`}
            className={cn('php-tank relative flex min-h-[264px] flex-col-reverse gap-[3px] p-[3px]', className)}
        >
            <li
                aria-hidden="true"
                className="pointer-events-none absolute inset-y-0 left-0 w-[102px] rounded-lg border border-line-strong"
            />
            {layers.map((layer) => (
                <li
                    key={layer.key}
                    className="grid min-h-10 grid-cols-[96px_20px_minmax(0,1fr)] items-stretch gap-x-2"
                    style={{ flex: `${layer.mb} 1 0px` }}
                >
                    <span
                        aria-hidden="true"
                        className={cn('relative overflow-hidden rounded-[5px]', looks[layer.key].all)}
                    >
                        {looks[layer.key].now && share(layer) > 0 && (
                            <i
                                className={cn('absolute inset-x-0 bottom-0 min-h-[3px]', looks[layer.key].now)}
                                style={{ height: `${share(layer)}%` }}
                            />
                        )}
                    </span>
                    <svg
                        aria-hidden="true"
                        viewBox="0 0 20 12"
                        width={20}
                        height={12}
                        className="self-center text-line-strong"
                    >
                        <path d="M1 11h4c5 0 4-10 9-10h5" fill="none" stroke="currentColor" />
                    </svg>
                    <span className="flex min-w-0 flex-col justify-center">
                        <span
                            className={cn(
                                'text-[12.5px] leading-[18px] text-fg',
                                (layer.key === 'kept' || layer.key === 'free') && 'text-fg-2',
                            )}
                        >
                            {layer.label}
                        </span>
                        <span className="nums text-[11.5px] leading-4 text-fg-muted">{layer.note}</span>
                    </span>
                </li>
            ))}
        </ul>
    );
}

/** The same, lying down with its names under it, for places with little height. */
export function MemoryStrip({ memory, className }: { memory: ServerMemory; className?: string }) {
    const { layers } = memoryLayers(memory);
    return (
        <div className={cn('flex flex-col gap-3', className)}>
            <div
                aria-hidden="true"
                className="php-tank flex h-7 gap-[2px] rounded-lg border border-line-strong p-[3px]"
            >
                {layers.map((layer) => (
                    <span
                        key={layer.key}
                        className={cn('relative min-w-1.5 overflow-hidden rounded-[4px]', looks[layer.key].all)}
                        style={{ flex: `${layer.mb} 1 0px` }}
                    >
                        {looks[layer.key].now && share(layer) > 0 && (
                            <i
                                className={cn('absolute inset-y-0 left-0 min-w-[2px]', looks[layer.key].now)}
                                style={{ width: `${share(layer)}%` }}
                            />
                        )}
                    </span>
                ))}
            </div>
            <ul
                aria-label={`${gigabytes(memory.total)} of memory`}
                className="flex flex-wrap gap-x-4 gap-y-1.5 text-[12px] leading-4"
            >
                {layers.map((layer) => (
                    <li key={layer.key} className="nums flex items-center gap-1.5 whitespace-nowrap text-fg-muted">
                        <Swatch layer={layer} />
                        {layer.label} <span className="text-fg">{gigabytes(layer.mb)}</span>
                    </li>
                ))}
            </ul>
        </div>
    );
}

function Swatch({ layer }: { layer: MemoryLayer }) {
    const { all, now } = looks[layer.key];
    return (
        <i
            aria-hidden="true"
            className={cn(
                'relative h-3 w-3 shrink-0 overflow-hidden rounded-[3px]',
                all || 'ring-1 ring-inset ring-line-strong',
            )}
        >
            {now && <span className={cn('absolute inset-x-0 bottom-0 h-1', now)} />}
        </i>
    );
}

/** What one program uses now, of the most it may use. */
export function UseBar({ part, kind, full = false }: { part: number; kind: MemoryLayer['key']; full?: boolean }) {
    const style: CSSProperties = { width: `${Math.min(100, Math.max(part * 100, 2))}%` };
    return (
        <span aria-hidden="true" className={cn('block h-1.5 overflow-hidden rounded-full', looks[kind].all)}>
            <i
                className={cn('php-follow block h-full rounded-full', full ? 'bg-cell-warn' : looks[kind].now)}
                style={style}
            />
        </span>
    );
}
