import type { CSSProperties } from 'react';

import { Card, CardHeader } from '@/components/Card';
import { StatusMark } from '@/components/StatusLed';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { memoryLayers, type MemoryLayer } from '@/lib/databasePrograms';
import { formatGigabytes as gigabytes } from '@/lib/format';
import type { ServerMemory } from '@/types/models';

/** PostgreSQL is grey and what came beside it green, so the new one stands out. */
const looks: Record<MemoryLayer['key'], { all: string; now?: string }> = {
    kept: { all: 'php-kept ring-1 ring-inset ring-line-strong/60' },
    panel: { all: 'bg-cell-info' },
    postgresql: { all: 'bg-cell-neutral/45', now: 'bg-cell-neutral' },
    mysql: { all: 'bg-cell-quiet', now: 'bg-cell-ok' },
    mariadb: { all: 'bg-cell-quiet', now: 'bg-cell-ok' },
    redis: { all: 'bg-cell-quiet' },
    free: { all: '' },
};

/** Where a person chooses a database, the chosen one is the green one. */
const lookOf = (key: MemoryLayer['key'], chosen?: string | null) =>
    chosen === undefined || key === 'kept' || key === 'free' || key === 'redis' || key === 'panel'
        ? looks[key]
        : looks[key === chosen ? 'mysql' : 'postgresql'];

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
                <StatusMark tone={short ? 'warn' : 'ok'} />
                {short ? 'too little when all are busy' : 'stays free when all are busy'}
            </span>
        </p>
    );
}

/** The memory of a server, standing, with a name beside each part. */
export function MemoryTower({
    memory,
    chosen,
    className,
}: {
    memory: ServerMemory;
    chosen?: string | null;
    className?: string;
}) {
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
                        className={cn('relative overflow-hidden rounded-knob', lookOf(layer.key, chosen).all)}
                    >
                        {lookOf(layer.key, chosen).now && share(layer) > 0 && (
                            <i
                                className={cn('absolute inset-x-0 bottom-0 min-h-[3px]', lookOf(layer.key, chosen).now)}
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

/**
 * The same, lying down with its names under it, for places with little height. On a phone each name has a
 * row, with the newest first.
 */
export function MemoryStrip({
    memory,
    rows = false,
    chosen,
    className,
}: {
    memory: ServerMemory;
    rows?: boolean;
    chosen?: string | null;
    className?: string;
}) {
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
                        className={cn('relative min-w-1.5 overflow-hidden rounded-sm', lookOf(layer.key, chosen).all)}
                        style={{ flex: `${layer.mb} 1 0px` }}
                    >
                        {lookOf(layer.key, chosen).now && share(layer) > 0 && (
                            <i
                                className={cn('absolute inset-y-0 left-0 min-w-[2px]', lookOf(layer.key, chosen).now)}
                                style={{ width: `${share(layer)}%` }}
                            />
                        )}
                    </span>
                ))}
            </div>
            <ul
                aria-label={`${gigabytes(memory.total)} of memory`}
                className={cn('text-[12px] leading-4', rows ? 'grid gap-2' : 'flex flex-wrap gap-x-4 gap-y-1.5')}
            >
                {rows
                    ? layers
                          .filter(({ key }) => key !== 'free')
                          .reverse()
                          .map((layer) => (
                              <li key={layer.key} className="nums flex items-center gap-2 text-fg-muted">
                                  <Swatch layer={layer} chosen={chosen} />
                                  <span className="flex-1 text-[13px] leading-5 font-medium text-fg">
                                      {layer.label}
                                  </span>
                                  {layer.key === 'panel'
                                      ? layer.note
                                      : (layer.amount ?? `at most ${gigabytes(layer.mb)}`)}
                              </li>
                          ))
                    : layers.map((layer) => (
                          <li
                              key={layer.key}
                              className="nums flex items-center gap-1.5 whitespace-nowrap text-fg-muted"
                          >
                              <Swatch layer={layer} chosen={chosen} />
                              {layer.label} <span className="text-fg">{layer.amount ?? gigabytes(layer.mb)}</span>
                          </li>
                      ))}
            </ul>
        </div>
    );
}

function Swatch({ layer, chosen }: { layer: MemoryLayer; chosen?: string | null }) {
    const { all, now } = lookOf(layer.key, chosen);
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

/** What a new site means for the memory of a server. */
export function MemoryCard({
    server,
    memory,
    chosen,
    className,
}: {
    server: string;
    /** Null before the first reading. */
    memory: ServerMemory | null;
    chosen: string | null;
    className?: string;
}) {
    const roomy = useRoomy();
    return (
        <Card as="section" aria-label={`Memory of ${server}`} className={cn('flex flex-col', className)}>
            <CardHeader
                icon="memory"
                title={
                    <span title={server} className="min-w-0 truncate">
                        Memory of {server}
                    </span>
                }
                beside
                description={memory && <span className="nums whitespace-nowrap">{gigabytes(memory.total)}</span>}
                className="flex-nowrap"
            />
            {memory ? (
                <div className="flex flex-1 flex-col gap-2.5 px-4 pb-4">
                    <MemoryLeft memory={memory} />
                    {roomy ? (
                        <MemoryTower memory={memory} chosen={chosen} className="flex-1" />
                    ) : (
                        <MemoryStrip memory={memory} chosen={chosen} rows />
                    )}
                </div>
            ) : (
                <p className="px-4 pb-4 text-[12.5px] leading-5 text-fg-muted">
                    Sokmo has no reading of this server yet. Its memory shows here after the first one.
                </p>
            )}
        </Card>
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
