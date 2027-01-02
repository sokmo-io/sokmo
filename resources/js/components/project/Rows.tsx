import { Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { PartMark, partName } from '@/components/icons/Chips';
import { SiteKind, SiteMark } from '@/components/SiteMark';
import { cn } from '@/lib/cn';
import { formatBytes, formatDateTime, formatNumber, plural } from '@/lib/format';
import { lookFor, siteStatus } from '@/lib/status';
import type { DatabaseKind } from '@/types/models';
import type { ProjectServer, ProjectSite } from '@/types/pages';

import { Dot } from './ServerParts';

export const ROW = 52;
export const LOW_ROW = 46;

/** The line above a row, over the text only; the first one closes the head of the card. */
export const ruled =
    'relative before:absolute before:inset-x-4 before:top-0 before:h-px before:bg-line-muted first:before:inset-x-0 first:before:bg-line';

const row = cn(ruled, 'flex items-center gap-3 px-4 text-[13px] leading-[18px]');
const small = 'truncate text-[12px] leading-4 text-fg-muted';
const height = (low?: boolean) => (low ? 'h-[46px]' : 'h-[52px]');

export function SiteName({ site }: { site: ProjectSite }) {
    return (
        <>
            <span className="grid size-5 shrink-0 place-items-center">
                <SiteMark site={site} size={site.favicon_url ? 18 : 20} />
            </span>
            <span className="grid min-w-0 flex-1">
                <span className="flex min-w-0 items-center gap-1.5">
                    <Link
                        href={`/sites/${site.id}`}
                        prefetch
                        title={site.name}
                        className="stretch-link min-w-0 truncate font-medium text-fg"
                    >
                        {site.name}
                    </Link>
                    <SiteKind site={site} />
                </span>
                <span title={site.domain} className={small}>
                    {site.domain}
                </span>
            </span>
        </>
    );
}

export function SiteState({ site }: { site: ProjectSite }) {
    const { label, tone } = lookFor(siteStatus, site.status);
    return (
        <span className="flex shrink-0 items-center gap-1.5 text-[12px] text-fg-2">
            <Dot tone={tone} />
            {label}
        </span>
    );
}

export function SiteRow({ site, low }: { site: ProjectSite; low?: boolean }) {
    return (
        <li className={cn(row, height(low), 'transition-colors duration-100 hover:bg-hover')}>
            <SiteName site={site} />
            <SiteState site={site} />
        </li>
    );
}

const programWords = (kind: DatabaseKind, keeper?: ProjectServer) => {
    const version = keeper?.databases.find((kept) => kept.kind === kind)?.version;
    return version ? `${partName(kind)} ${version}` : partName(kind);
};

/** The MySQL mark is wider than the others, so it gets less height for the same weight. */
export function ProgramMark({ kind, className }: { kind: DatabaseKind; className?: string }) {
    return (
        <span aria-hidden="true" className={cn('grid w-[30px] shrink-0 place-items-center', className)}>
            <PartMark part={kind} size={kind === 'mysql' ? 19 : 20} />
        </span>
    );
}

type Database = NonNullable<ProjectSite['database']>;

/** The last known size. Nothing before the first answer, never a zero. */
export function DatabaseSize({ database: { bytes, measured_at } }: { database: Database }) {
    if (bytes === null) return null;
    return (
        <span
            title={measured_at ? `Measured ${formatDateTime(measured_at)}` : undefined}
            // The server renders in its own time zone.
            suppressHydrationWarning
            className="relative z-[1] shrink-0 text-[12.5px] whitespace-nowrap text-fg tabular-nums"
        >
            {formatBytes(bytes)}
        </span>
    );
}

export function DatabaseName({
    site,
    database,
    keeper,
    stretch = false,
    narrow = false,
}: {
    site: ProjectSite;
    database: Database;
    keeper?: ProjectServer;
    stretch?: boolean;
    /** On a phone the site stands above it, so the program says enough. */
    narrow?: boolean;
}) {
    return (
        <span className="grid min-w-0 flex-1">
            <Link
                href={`/sites/${site.id}/database`}
                title={database.name}
                aria-label={`${database.name}, database of ${site.name}`}
                className={cn(
                    'min-w-0 font-medium text-fg',
                    stretch ? 'stretch-link' : 'tap-compact relative z-[1] w-fit max-w-full hover:underline',
                    narrow && '@max-[640px]/page:hidden',
                )}
            >
                <span className="block truncate">{database.name}</span>
            </Link>
            <span className={small}>{programWords(database.kind, keeper)}</span>
        </span>
    );
}

export function DatabaseRow({ site, keeper, low }: { site: ProjectSite; keeper: ProjectServer; low?: boolean }) {
    if (!site.database) return null;
    return (
        <li className={cn(row, height(low), 'transition-colors duration-100 hover:bg-hover')}>
            <ProgramMark kind={site.database.kind} />
            <DatabaseName site={site} database={site.database} keeper={keeper} stretch />
            <DatabaseSize database={site.database} />
        </li>
    );
}

/** The last row of a card: the rest of a list, or why there is none. */
export function LastRow({ children }: { children: ReactNode }) {
    return <li className={cn(row, 'min-h-11 py-2 text-[12.5px] text-fg-muted')}>{children}</li>;
}

/** What a database server keeps, by program. */
export function ProgramRows({ server }: { server: ProjectServer }) {
    if (server.databases.length === 0) return null;
    return (
        <>
            {server.databases.map(({ kind, version, count, bytes }) => (
                <li key={kind} className={cn(row, height())}>
                    <ProgramMark kind={kind} />
                    <span className="grid min-w-0 flex-1">
                        <span className="truncate font-medium text-fg">
                            {partName(kind)} {version}
                        </span>
                        <span className={small}>{count > 0 ? plural(count, 'database') : 'No databases yet'}</span>
                    </span>
                    {bytes !== null && (
                        <span className="shrink-0 text-[12.5px] whitespace-nowrap text-fg tabular-nums">
                            {formatBytes(bytes)}
                        </span>
                    )}
                </li>
            ))}
            {!!server.largest?.length && (
                <li
                    className={cn(
                        ruled,
                        'grid grid-cols-[minmax(0,1fr)] gap-[5px] px-4 py-[11px] text-[12px] leading-[18px] text-fg-2',
                    )}
                >
                    <span className="text-fg-muted">Largest</span>
                    {server.largest.map(({ name, bytes }) => (
                        <span key={name} className="flex justify-between gap-2">
                            <span title={name} className="min-w-0 truncate">
                                {name}
                            </span>
                            <span className="shrink-0 tabular-nums">{formatBytes(bytes)}</span>
                        </span>
                    ))}
                </li>
            )}
        </>
    );
}

export function MoreSites({ server, project, shown }: { server: ProjectServer; project: string; shown: number }) {
    if (server.sites <= shown) return null;
    return (
        <LastRow>
            <Link
                href={`/sites?project=${project}&server=${encodeURIComponent(server.name)}`}
                className="tap-compact stretch-link text-accent-fg hover:underline"
            >
                See all {formatNumber(server.sites)} sites
            </Link>
        </LastRow>
    );
}
