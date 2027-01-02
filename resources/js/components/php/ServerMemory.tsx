import { Card, CardHeader } from '@/components/Card';
import { StatusMark } from '@/components/StatusLed';
import { cn } from '@/lib/cn';
import { formatList, plural } from '@/lib/format';
import { megabytes, phpHit, type PhpUse } from '@/lib/phpValues';
import type { PhpValues, SiteDetail } from '@/types/models';

interface Layer {
    key: string;
    mb: number;
    label: string;
    note?: string;
    look: string;
    strong?: boolean;
}

/** From the bottom of the server to its top. What does not fit stands above the end. */
function layersOf(site: string, { memory, neighbours }: PhpValues, use: PhpUse): Layer[] {
    const { most, room, free } = use;
    return [
        {
            key: 'kept',
            mb: memory!.kept,
            label: formatList([
                'System',
                ...(memory!.database ? ['database'] : []),
                ...(memory!.panel ? ['Sokmo panel'] : []),
                ...(memory!.redis ? ['Redis'] : []),
            ]),
            note: `${megabytes(memory!.kept)}, always kept`,
            look: 'php-kept',
        },
        {
            key: 'mine',
            mb: Math.min(most, room),
            label: site,
            note: `at most ${megabytes(most)}`,
            look: 'bg-cell-quiet',
            strong: true,
        },
        ...(free > 0
            ? [
                  {
                      key: 'free',
                      mb: free,
                      label: neighbours ? `For ${plural(neighbours, 'other site')}` : 'Free',
                      note: megabytes(free),
                      look: 'bg-raised',
                  },
              ]
            : []),
        ...(free < 0
            ? [
                  {
                      key: 'over',
                      mb: -free,
                      label: 'More than there is',
                      note: megabytes(-free),
                      look: use.tooMuch ? 'bg-cell-warn' : 'bg-cell-neutral',
                  },
              ]
            : []),
    ];
}

/** The sum, and whether it fits. */
function MemorySum({ use, others, className }: { use: PhpUse; others: number; className?: string }) {
    const { memory, processes, most, free, tooMuch, open } = use;
    return (
        <div className="flex flex-col gap-1.5">
            <p className="nums flex flex-wrap items-baseline gap-x-2 text-[19px] leading-7 tracking-[-0.03em] text-fg">
                <span>{processes}</span>
                <span className="text-fg-subtle">×</span>
                <span>{megabytes(memory)}</span>
                <span className="text-fg-subtle">=</span>
                <b className={cn('font-semibold', tooMuch && 'text-attention-fg')}>{megabytes(most)}</b>
            </p>
            <p className={cn('flex items-start gap-1.5 text-[12.5px] leading-[18px] text-fg-2', className)}>
                <span className="grid h-[18px] place-items-center">
                    <StatusMark tone={tooMuch ? 'warn' : free < 0 || open ? 'neutral' : 'ok'} />
                </span>
                <span>
                    {free < 0
                        ? `If all ${processes} need that much at once, ${megabytes(-free)} are missing. The server then stops processes${others ? ', also those of your other sites' : ''}.`
                        : open
                          ? `Fits with ${megabytes(memory)} for each, but the app gave a page more.`
                          : others
                            ? `Fits, also when all are busy. Your ${plural(others, 'other site')} share the rest.`
                            : 'Fits, also when all are busy.'}
                </span>
            </p>
        </div>
    );
}

/** The same picture in the sheet of one value, where it moves with the thumb. */
export function MemoryPicture({ values, use }: { values: PhpValues; use: PhpUse }) {
    return (
        <div className="flex flex-col gap-3 border-t border-line-muted pt-4">
            {/* As high as the longest sentence, so − and + stay under the thumb. */}
            <MemorySum use={use} others={values.neighbours} className="min-h-9 max-[379px]:min-h-[54px]" />
            <MemoryBar values={values} use={use} className="h-5" />
        </div>
    );
}

/** How much of the server this site may use: its processes one by one, and what they are of the whole. */
export function ServerMemory({
    site,
    values,
    use,
    className,
}: {
    site: SiteDetail;
    values: PhpValues;
    use: PhpUse;
    className?: string;
}) {
    const { memory, processes, tooMuch } = use;
    const layers = layersOf(site.name, values, use);
    const full = phpHit(values, 'processes');
    const busy = full ? (values.chosen.processes ?? values.usual.processes ?? 0) : (values.used?.processes?.most ?? 0);
    return (
        <Card as="section" aria-labelledby="php-server-title" className={cn('flex flex-col', className)}>
            <CardHeader
                id="php-server-title"
                title="Server memory"
                icon="server"
                beside
                description={
                    <span className="[overflow-wrap:anywhere]">
                        <span className="font-mono">{site.server_name}</span> ·{' '}
                        <span className="nums whitespace-nowrap">{megabytes(values.memory!.total)}</span>
                    </span>
                }
            />
            <div className="flex flex-1 flex-col gap-4 border-t border-line-muted p-4 pt-3">
                <MemorySum use={use} others={values.neighbours} />
                <div
                    aria-hidden="true"
                    className={cn('php-tank flex h-9 max-xl:hidden', processes > 24 ? 'gap-px' : 'gap-[3px]')}
                >
                    {Array.from({ length: processes }, (_, index) => (
                        <i
                            key={index}
                            className={cn(
                                'max-w-9 min-w-0 flex-1 rounded-[3px]',
                                index < busy
                                    ? 'bg-cell-ok'
                                    : (index + 1) * memory <= use.room
                                      ? 'bg-cell-quiet'
                                      : tooMuch
                                        ? 'bg-cell-warn'
                                        : 'bg-cell-neutral',
                            )}
                        />
                    ))}
                </div>
                {busy > 0 && (
                    <p className="-mt-2 text-[12px] leading-4 text-fg-muted max-xl:hidden">
                        At most <span className="nums text-fg-2">{busy}</span> of them were busy at once
                        {values.used?.running !== undefined && `, ${values.used.running} running now`}.
                    </p>
                )}
                <Tank layers={layers} total={values.memory!.total} tooMuch={tooMuch} />
                <div className="flex flex-col gap-3 xl:hidden">
                    <MemoryBar values={values} use={use} className="h-5" />
                    <ul className="flex flex-wrap gap-x-5 gap-y-2 text-[12px] leading-4 max-sm:grid max-sm:grid-cols-2 max-sm:gap-x-3">
                        {layers.map((layer) => (
                            <li key={layer.key} className="flex min-w-0 items-start gap-2">
                                <i
                                    aria-hidden="true"
                                    className={cn('mt-1 h-2 w-3 shrink-0 rounded-[2px]', layer.look)}
                                />
                                <span className="min-w-0 [overflow-wrap:anywhere] text-fg-2">
                                    {layer.label}{' '}
                                    <span className="nums whitespace-nowrap text-fg">
                                        {layer.key === 'mine' ? layer.note : megabytes(layer.mb)}
                                    </span>
                                </span>
                            </li>
                        ))}
                    </ul>
                </div>
            </div>
        </Card>
    );
}

/** The least height of a name beside the tank, so that two never stand on each other. */
const NAME = 44;

/** The memory of the server, standing: the system at the bottom, then this site, and what is left above it. */
function Tank({ layers, total, tooMuch }: { layers: Layer[]; total: number; tooMuch: boolean }) {
    const over = layers.some((layer) => layer.key === 'over');
    return (
        <ul
            aria-label={`${megabytes(total)} of memory`}
            className="php-tank flex min-h-[264px] flex-1 flex-col-reverse gap-[2px] max-xl:hidden"
        >
            {layers.map((layer) => (
                <li
                    key={layer.key}
                    className={cn(
                        'relative grid grid-cols-[116px_minmax(0,1fr)] gap-x-3.5',
                        layer.key === 'over' && 'mb-1',
                    )}
                    style={{ flex: `${layer.mb} 1 ${NAME}px` }}
                >
                    <i aria-hidden="true" className={cn('rounded-[3px]', layer.look)} />
                    <span className="flex min-w-0 flex-col justify-center text-[12px] leading-[17px]">
                        <span
                            title={layer.label}
                            className={cn(
                                'line-clamp-2 [overflow-wrap:anywhere]',
                                layer.strong ? 'font-semibold text-fg' : 'text-fg-2',
                            )}
                        >
                            {layer.label}
                        </span>
                        <span
                            className={cn(
                                'nums text-[11.5px]',
                                layer.key === 'over' && tooMuch ? 'text-attention-fg' : 'text-fg-muted',
                            )}
                        >
                            {layer.note}
                        </span>
                    </span>
                    {layer.key === 'over' && (
                        <i aria-hidden="true" className="absolute -bottom-[5px] -left-1.5 w-32 border-t-2 border-fg" />
                    )}
                </li>
            ))}
            {over && <li className="sr-only">The server ends below what is more than there is.</li>}
        </ul>
    );
}

/** The tank lying down, for places with little room. */
export function MemoryBar({ values, use, className }: { values: PhpValues; use: PhpUse; className?: string }) {
    const { most, room, free, tooMuch } = use;
    const kept = values.memory!.kept;
    const all = kept + Math.max(room, most);
    const part = (mb: number, look: string) => (
        <i className={cn('php-follow block', look)} style={{ width: `${(mb / all) * 100}%` }} />
    );
    return (
        <span
            aria-hidden="true"
            className={cn('flex gap-px overflow-hidden rounded-[3px] bg-raised ring-1 ring-line-strong', className)}
        >
            {part(kept, 'php-kept')}
            {part(Math.min(most, room), 'bg-cell-quiet')}
            {free < 0 && part(-free, tooMuch ? 'bg-cell-warn' : 'bg-cell-neutral')}
        </span>
    );
}
