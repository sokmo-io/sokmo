import { Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { Icon } from '@/components/Icon';
import { PlaceName } from '@/components/icons/Flag';
import { MeterBar } from '@/components/Meters';
import { Time } from '@/components/Time';
import { cn } from '@/lib/cn';
import { formatDiskUse, formatMemoryUse, UNKNOWN } from '@/lib/format';
import { placeOf } from '@/lib/places';
import { percentOf } from '@/lib/projectMap';
import { lookFor, serverStatus, type Tone } from '@/lib/status';
import type { ProjectServer, Use } from '@/types/pages';

const dots: Record<Tone, string> = {
    ok: 'bg-success-fg',
    info: 'bg-info-fg',
    warn: 'bg-attention-fg',
    bad: 'bg-danger-fg',
    done: 'bg-fg-subtle',
    neutral: 'bg-fg-subtle',
};

export function Dot({ tone, className }: { tone: Tone; className?: string }) {
    return <i aria-hidden="true" className={cn('size-1.5 shrink-0 rounded-full', dots[tone], className)} />;
}

export function serverTone(server: ProjectServer): Tone {
    if (server.unreachable_since || server.stopped.length > 0) return 'bad';
    return server.open_alerts.length > 0 ? 'warn' : lookFor(serverStatus, server.status).tone;
}

/** The end that stays: "-app-1" of "acme-europe-app-1", or the last characters when that is long. */
const tailOf = (name: string) => /-[^-]+-\d+$|-[^-]+$/.exec(name)?.[0].match(/^.{2,8}$/)?.[0].length ?? 4;

/** A name that is cut in its middle: servers often differ only in the last characters. */
export function CutName({ name }: { name: string }) {
    if (name.length <= 12) return <span className="block truncate">{name}</span>;
    const tail = tailOf(name);
    return (
        <span className="flex min-w-0 whitespace-pre">
            <span className="min-w-0 truncate">{name.slice(0, -tail)}</span>
            <span className="shrink-0">{name.slice(-tail)}</span>
        </span>
    );
}

const kindOf = {
    app_database: 'App + database',
    app: 'App server',
    database: 'Database server',
} as const;

/** "App server · Frankfurt", or what keeps the server from its work. `brief` where the levels stand beside it. */
export function ServerFacts({
    server,
    brief = false,
    placeClass,
}: {
    server: ProjectServer;
    brief?: boolean;
    placeClass?: string;
}) {
    const place = brief ? null : placeOf(server.provider, server.region);
    const from = server.project && (
        <span title={server.project} className="truncate">
            · from {server.project}
        </span>
    );
    if (server.unreachable_since) {
        return (
            <>
                <span className="truncate text-danger-fg">
                    {server.reached_at ? <Time at={server.reached_at} prefix="Last answer " /> : 'Does not answer'}
                </span>
                {from}
            </>
        );
    }
    if (server.status !== 'ready') {
        const { label, tone } = lookFor(serverStatus, server.status);
        return <span className={cn('truncate', tone === 'bad' && 'text-danger-fg')}>{label}</span>;
    }
    return (
        <>
            <span className={brief ? 'truncate' : 'shrink-0'}>{kindOf[server.role]}</span>
            {place && (
                <span className={cn('flex shrink-0 items-center gap-1.5', placeClass)}>
                    <span aria-hidden="true">·</span>
                    <PlaceName place={place} />
                </span>
            )}
            {from}
        </>
    );
}

/** The top of a server's card. Its height is fixed, because the lines meet the middle of its icon. */
export function ServerHead({
    server,
    facts,
    low = false,
    className,
    children,
}: {
    server: ProjectServer;
    facts?: ReactNode;
    /** 68 px instead of 64 px, with room for two small meters. */
    low?: boolean;
    className?: string;
    children?: ReactNode;
}) {
    const keeps = server.role === 'database';
    const bad = serverTone(server) === 'bad';
    return (
        <div
            className={cn(
                'relative flex shrink-0 items-center gap-3 rounded-t-[7px] px-4 transition-colors duration-100',
                low ? 'h-[68px]' : 'h-16',
                bad
                    ? 'bg-[radial-gradient(90%_150%_at_0_0,color-mix(in_srgb,var(--color-danger-fg)_13%,transparent),transparent_70%)]'
                    : keeps
                      ? 'bg-[radial-gradient(90%_150%_at_0_0,color-mix(in_srgb,var(--color-info-fg)_13%,transparent),transparent_70%)]'
                      : 'bg-[radial-gradient(90%_150%_at_0_0,color-mix(in_srgb,var(--color-mark)_10%,transparent),transparent_70%)]',
                className,
            )}
        >
            <span
                aria-hidden="true"
                className={cn(
                    'grid size-9 shrink-0 place-items-center rounded-lg border border-line-strong bg-raised',
                    bad ? 'text-danger-fg' : keeps ? 'text-info-fg' : 'text-accent-fg',
                )}
            >
                <Icon name={keeps ? 'database' : server.role === 'app' ? 'site' : 'server'} size={18} />
            </span>
            <div className="grid min-w-0 flex-1 gap-0.5">
                <h2 className="min-w-0 font-mono text-[14px] leading-5 font-medium text-fg">
                    <Link href={`/servers/${server.id}`} title={server.name} className="stretch-link block">
                        <CutName name={server.name} />
                    </Link>
                </h2>
                <p className="flex min-w-0 items-center gap-1.5 text-[12px] leading-4 whitespace-nowrap text-fg-muted">
                    {facts ?? <ServerFacts server={server} brief={low} />}
                </p>
            </div>
            {children}
        </div>
    );
}

/** "2.1 of 3.8 GB". */
export const useWords = (use: Use | null, what: 'Memory' | 'Storage') =>
    use ? (what === 'Memory' ? formatMemoryUse(use) : formatDiskUse(use)).replace('/', 'of') : UNKNOWN;

const sizes = { full: 'h-2 rounded-[5px]', small: 'h-[3px] rounded-[2px]' };

/** How full it is, with the numbers. */
export function Level({
    what,
    use,
    size = 'full',
    faded = false,
}: {
    what: 'Memory' | 'Storage';
    use: Use | null;
    size?: keyof typeof sizes;
    faded?: boolean;
}) {
    return (
        <div
            className={cn(
                'grid content-start whitespace-nowrap text-fg-muted',
                size === 'full' ? 'gap-1.5 text-[12px] leading-4' : 'gap-0.5 text-[11.5px] leading-[15px]',
                faded && 'opacity-55',
            )}
        >
            <span className="flex justify-between gap-2">
                {what}
                <span className="font-medium text-fg tabular-nums">{useWords(use, what)}</span>
            </span>
            <MeterBar lively label={what} percent={percentOf(use)} className={sizes[size]} />
        </div>
    );
}

export function Levels({ server, className }: { server: ProjectServer; className?: string }) {
    return (
        <div className={cn('grid shrink-0 grid-cols-2 gap-4 px-4 pb-4 @max-[300px]/page:gap-2.5', className)}>
            <Level what="Memory" use={server.memory} />
            <Level what="Storage" use={server.storage} faded={!!server.unreachable_since} />
        </div>
    );
}
