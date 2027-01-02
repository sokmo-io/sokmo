import { Card, CardHeader } from '@/components/Card';
import { Skeleton } from '@/components/Skeleton';
import { Unknown } from '@/components/Unknown';
import { cn } from '@/lib/cn';
import { exactBytes, formatBytes, formatNumber, plural } from '@/lib/format';
import type { SiteDatabase } from '@/types/pages';

/** The most connections that the login of a site may have open at once (sokmo-engine's `database_sql`). */
const MOST_CONNECTIONS = 31;

/** How much this database takes of its server: the disk as one column, and its connections one by one. */
export function DatabaseSpace({
    server,
    facts,
    disk,
    loading,
    className,
}: {
    server?: string;
    facts?: SiteDatabase['facts'];
    /** Used and total bytes. */
    disk?: [number, number] | null;
    loading: boolean;
    className?: string;
}) {
    return (
        <Card as="section" aria-labelledby="database-space-title" className={cn('flex flex-col', className)}>
            <CardHeader
                id="database-space-title"
                title="Space"
                icon="disk"
                beside
                description={
                    server && (
                        <span className="[overflow-wrap:anywhere]">
                            {server}
                            {disk && (
                                <>
                                    {' '}
                                    · <span className="nums whitespace-nowrap">{formatBytes(disk[1])}</span>
                                </>
                            )}
                        </span>
                    )
                }
            />
            <div className="flex flex-1 flex-col gap-5 border-t border-line-muted p-4 pt-3 max-xl:grid max-xl:grid-cols-1 max-xl:gap-4 md:max-xl:grid-cols-2 md:max-xl:gap-x-8">
                <div>
                    <p
                        title={facts && exactBytes(facts.bytes)}
                        className="nums text-[19px] leading-7 font-semibold tracking-[-0.03em] text-fg"
                    >
                        {facts ? formatBytes(facts.bytes) : loading ? <Skeleton className="w-20" /> : <Unknown />}
                    </p>
                    <p className="text-[12.5px] leading-[18px] text-fg-2">
                        {facts ? (
                            <>in {plural(facts.tables, 'table')}</>
                        ) : loading ? (
                            <Skeleton className="w-24" />
                        ) : (
                            'The size is not known now.'
                        )}
                    </p>
                </div>
                <Connections open={facts?.connections} loading={loading} />
                {disk && facts && <Disk bytes={facts.bytes} used={disk[0]} total={disk[1]} />}
            </div>
        </Card>
    );
}

function Connections({ open, loading }: { open?: number; loading: boolean }) {
    if (open === undefined && !loading) return null;
    const many = open !== undefined && open >= MOST_CONNECTIONS * 0.8;
    return (
        <div className="flex flex-col justify-center gap-2">
            <p className="text-[12.5px] leading-[18px] text-fg-2">
                {open === undefined ? (
                    <Skeleton className="w-40" />
                ) : (
                    <>
                        <span className={cn('nums font-medium', many ? 'text-attention-fg' : 'text-fg')}>
                            {formatNumber(open)} of {MOST_CONNECTIONS}
                        </span>{' '}
                        connections busy now
                    </>
                )}
            </p>
            <div aria-hidden="true" className="flex h-6 gap-[3px]">
                {Array.from({ length: MOST_CONNECTIONS }, (_, index) => (
                    <i
                        key={index}
                        className={cn(
                            'min-w-0 flex-1 rounded-[2px]',
                            index < (open ?? 0) ? (many ? 'bg-cell-warn' : 'bg-cell-ok') : 'bg-raised',
                        )}
                    />
                ))}
            </div>
        </div>
    );
}

function Disk({ bytes, used, total }: { bytes: number; used: number; total: number }) {
    // The two readings are a few minutes apart, so the parts never add up to more than the whole.
    const others = Math.max(0, used - bytes);
    const free = Math.max(0, total - used);
    const parts = [
        { key: 'free', label: 'Free', size: free, look: 'bg-raised' },
        { key: 'mine', label: 'This database', size: bytes, look: 'bg-cell-ok' },
        { key: 'others', label: 'Everything else', size: others, look: 'bg-line-strong' },
    ];
    // Lying down it reads from the left, so what is used comes first. Standing, it fills from the bottom.
    return (
        <div className="flex min-h-[176px] flex-1 gap-3.5 max-xl:min-h-0 max-xl:flex-col max-xl:gap-3 md:max-xl:col-span-2">
            <div
                aria-hidden="true"
                className="flex w-[116px] flex-col gap-[2px] max-xl:h-4 max-xl:w-full max-xl:flex-row-reverse"
            >
                {parts.map((part) => (
                    <i
                        key={part.key}
                        className={cn('min-h-[4px] min-w-[4px] rounded-[3px]', part.look)}
                        style={{ flex: `${part.size / total} 1 0%` }}
                    />
                ))}
            </div>
            <dl className="flex min-w-0 flex-1 flex-col gap-[2px] text-[12px] leading-[17px] max-xl:flex-col-reverse max-xl:gap-1.5 sm:max-xl:flex-row-reverse sm:max-xl:justify-between sm:max-xl:gap-4">
                {parts.map((part) => (
                    <div
                        key={part.key}
                        className="flex min-h-[36px] min-w-0 flex-col justify-center max-xl:min-h-0 max-xl:flex-row max-xl:items-center max-xl:justify-start max-xl:gap-2 xl:grow-(--part)"
                        style={{ ['--part' as string]: part.size / total }}
                    >
                        <i aria-hidden="true" className={cn('size-2 shrink-0 rounded-[2px] xl:hidden', part.look)} />
                        <dt className={part.key === 'mine' ? 'font-semibold text-fg' : 'text-fg-2'}>{part.label}</dt>
                        <dd className="nums text-[11.5px] whitespace-nowrap text-fg-muted max-sm:ml-auto">
                            {formatBytes(part.size)}
                        </dd>
                    </div>
                ))}
            </dl>
        </div>
    );
}
