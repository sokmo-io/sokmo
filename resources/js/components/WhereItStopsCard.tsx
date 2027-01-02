import { tile } from '@/components/Tile';
import { Link } from '@inertiajs/react';
import type { CSSProperties, ReactNode } from 'react';

import { Card, CardHeader, CardBody } from '@/components/Card';
import { Icon } from '@/components/Icon';
import { Server, X } from '@/components/icons';
import { Skeleton } from '@/components/Skeleton';
import { Time } from '@/components/Time';
import { useNow } from '@/hooks/useNow';
import { cn } from '@/lib/cn';
import { formatPercent } from '@/lib/format';
import type { IconName } from '@/lib/status';
import type { SiteDetail, StopKind, StopPart, StopState, WhereItStops } from '@/types/models';

const looks: Record<StopKind, { name: string; icon: IconName }> = {
    visitors: { name: 'Visitors', icon: 'domain' },
    web_server: { name: 'Web server', icon: 'network' },
    app: { name: 'App', icon: 'site' },
    database: { name: 'Database', icon: 'database' },
};

const states: Record<StopState, { said: string; icon: IconName; tile: string; mark: string; line: string }> = {
    ok: {
        said: 'Works',
        icon: 'badge-up',
        tile: 'border-success-line bg-success-muted text-success-fg',
        mark: 'text-success-fg',
        line: 'border-success-fg',
    },
    bad: {
        said: 'Problem',
        icon: 'badge-failed',
        tile: 'border-danger-line bg-danger-muted text-danger-fg',
        mark: 'text-danger-fg',
        line: 'border-danger-fg',
    },
    unknown: {
        said: 'Not known',
        icon: 'pending',
        tile: 'border-line bg-raised text-fg-muted',
        mark: 'text-fg-subtle',
        line: 'border-line-strong',
    },
};

/** Readings come every 5 minutes. An older one says its age. */
const FRESH_READING = 10 * 60_000;

/*
 * One grid for both shapes, so that a line can go from the edge of one box to the edge of the next, through the frame
 * of a server. Lying down, the parts take the odd columns of the second row. Upright, everything has a row of its own.
 */
const lying = '@min-[56rem]:[grid-column:var(--c)] @min-[56rem]:[grid-row:var(--r)]';
const at = (upright: number | string, column: number | string, row: number | string = 2) =>
    ({ '--u': upright, '--c': column, '--r': row }) as CSSProperties;
const place = cn('[grid-row:var(--u)]', lying);

function Frame({
    name,
    href,
    children,
    style,
}: {
    name: string;
    href: string;
    children?: ReactNode;
    style: [CSSProperties, CSSProperties];
}) {
    return (
        <>
            <div
                aria-hidden="true"
                data-frame=""
                style={style[0]}
                className={cn(
                    place,
                    '-mb-3 rounded-lg border border-dashed border-line-strong [grid-column:1] @min-[56rem]:-mx-[13px] @min-[56rem]:-mb-[13px]',
                )}
            />
            <div
                style={style[1]}
                className={cn(
                    place,
                    'relative z-[1] grid min-w-0 grid-cols-[16px_minmax(0,1fr)] content-start gap-x-2 px-3 pt-3 pb-2.5 text-[12px] leading-[18px] text-fg-muted [grid-column:1] @min-[56rem]:px-0',
                )}
            >
                <Server size={16} aria-hidden="true" className="mt-px text-fg-2" />
                <span className="flex min-w-0 flex-wrap items-baseline gap-x-2">
                    <Link
                        href={href}
                        className="tap-compact min-w-0 font-mono text-ui font-medium [overflow-wrap:anywhere] text-fg hover:underline"
                    >
                        {name}
                    </Link>
                    {children}
                </span>
            </div>
        </>
    );
}

function Box({ part, style, inside }: { part: StopPart | { kind: StopKind }; style: CSSProperties; inside: boolean }) {
    const { name, icon } = looks[part.kind];
    const known = 'state' in part ? part : null;
    const look = states[known?.state ?? 'unknown'];
    return (
        <div
            data-part={part.kind}
            style={style}
            className={cn(
                place,
                'relative grid min-w-0 grid-cols-[28px_minmax(0,1fr)] content-start gap-x-3 rounded-lg border border-line bg-subtle p-3 [grid-column:1]',
                inside && 'mx-3 @min-[56rem]:mx-0',
            )}
        >
            <span
                aria-hidden="true"
                className={cn(tile.sm, 'row-span-2 self-start border @min-[56rem]:row-span-1', look.tile)}
            >
                <Icon name={icon} size={16} />
            </span>
            <span className="text-ui font-medium @min-[56rem]:self-center">{name}</span>
            <span
                className={cn(
                    'col-start-2 mt-0.5 grid grid-cols-[14px_minmax(0,1fr)] gap-x-2 text-[12.5px] leading-[18px] text-fg-2 @min-[56rem]:col-span-2 @min-[56rem]:col-start-1 @min-[56rem]:mt-2 @min-[56rem]:min-h-9',
                    !known && part.kind === 'database' && 'min-h-9',
                )}
            >
                {known ? (
                    <>
                        <Icon name={look.icon} size={14} aria-hidden="true" className={cn('mt-0.5', look.mark)} />
                        <span className="[overflow-wrap:anywhere]">
                            {known.state !== 'unknown' && <span className="sr-only">{look.said}: </span>}
                            {known.fact}.
                            {known.since && (
                                <>
                                    {' Down since '}
                                    <Time at={known.since} mode="near" />.
                                </>
                            )}
                        </span>
                    </>
                ) : (
                    <Skeleton className="col-span-2 mt-1 w-4/5" />
                )}
            </span>
        </div>
    );
}

/** From the edge of one box to the edge of the next. The cross is in its middle, and the words beside it do not count. */
function Line({
    state,
    cut,
    style,
    inside,
    last,
}: {
    state: StopState;
    cut: string | null;
    style: CSSProperties;
    inside: boolean;
    last: boolean;
}) {
    return (
        <div
            data-line={state}
            style={style}
            className={cn(
                place,
                'relative [grid-column:1] @min-[56rem]:h-auto @min-[56rem]:w-auto',
                cut ? (last ? 'h-16' : 'h-11') : last ? 'h-7' : 'h-4',
                inside ? 'ml-3' : '',
                '@min-[56rem]:ml-0',
            )}
        >
            <i
                aria-hidden="true"
                className={cn(
                    // The middle of the icons: 1 px of border, 12 of padding and half of 28.
                    'absolute top-0 bottom-0 left-[26px] w-0 border-l-2 @min-[56rem]:top-[calc(50%-1px)] @min-[56rem]:right-0 @min-[56rem]:bottom-auto @min-[56rem]:left-0 @min-[56rem]:w-auto @min-[56rem]:border-t-2 @min-[56rem]:border-l-0',
                    states[state].line,
                    cut && '@min-[56rem]:border-dashed',
                )}
            />
            {cut && (
                <>
                    <span
                        aria-hidden="true"
                        data-cross=""
                        className="absolute top-[calc(50%-13px)] left-3.5 grid size-[26px] place-items-center rounded-full border border-danger-line bg-panel text-danger-fg @min-[56rem]:left-[calc(50%-13px)]"
                    >
                        <span className="grid size-full place-items-center rounded-full bg-danger-muted">
                            <X size={14} />
                        </span>
                    </span>
                    <span className="absolute top-1/2 right-0 left-[52px] -translate-y-1/2 text-[12px] leading-4 font-medium text-danger-fg @min-[56rem]:top-[calc(50%+19px)] @min-[56rem]:right-1 @min-[56rem]:left-1 @min-[56rem]:translate-y-0 @min-[56rem]:text-center">
                        <span className="sr-only">It stops here: </span>
                        {cut}
                    </span>
                </>
            )}
        </div>
    );
}

function Room({ room }: { room: NonNullable<WhereItStops['room']> }) {
    const now = useNow(30_000);
    const facts = [
        ['CPU', room.cpu_percent],
        ['memory', room.mem_used_percent],
        ['disk', room.disk_used_percent],
    ] as const;
    const known = facts.filter(([, value]) => value !== null);
    if (known.length === 0) return null;
    const old = now - Date.parse(room.at) > FRESH_READING;
    return (
        <span className="nums">
            {known.map(([name, value]) => `${name} ${formatPercent(value)}`).join(' · ')}
            {old && <Time at={room.at} prefix=", " />}
        </span>
    );
}

const NOTES = {
    old_agent:
        'To ask the server itself, Sokmo needs agent 0.15.0 or newer there. Until then this is what the last check says.',
    no_answer: 'The server did not answer Sokmo. This is what the last check says.',
};

/** The way from a visitor to the database, and the place where it stops. `undefined` while the server is asked. */
export function WhereItStopsCard({
    stops,
    site,
    hasDatabase,
    checkedAt,
}: {
    stops: WhereItStops | undefined;
    site: SiteDetail;
    hasDatabase: boolean;
    /** The last health check: all there is when the server gives no facts. */
    checkedAt?: string;
}) {
    const kinds: StopKind[] = ['visitors', 'web_server', 'app'];
    if (hasDatabase) kinds.push('database');
    const parts: Array<StopPart | { kind: StopKind }> = stops?.parts ?? kinds.map((kind) => ({ kind }));
    const [visitors, webServer, app, database] = parts;
    const server = stops?.server ?? { id: site.server_id, name: site.server_name ?? 'Its server' };
    const away = stops?.database_server ?? null;
    const outside = Boolean(away || stops?.database_elsewhere);
    const cut = (part?: StopPart | { kind: StopKind }) => (part && 'cut' in part ? part.cut : null);
    const line = (part: StopPart | { kind: StopKind }) => ('line' in part ? part.line : 'unknown');
    const lane = (part: StopPart | { kind: StopKind } | undefined, crossesFrames: number) =>
        cut(part) ? 128 + crossesFrames * 13 : 44 + crossesFrames * 12;
    const columns = [
        'minmax(0,1fr)',
        `${lane(webServer, 1)}px`,
        'minmax(0,1fr)',
        `${lane(app, 0)}px`,
        'minmax(0,1fr)',
        ...(database ? [`${lane(database, away ? 2 : outside ? 1 : 0)}px`, 'minmax(0,1fr)'] : []),
    ].join(' ');
    const lastFramed = !database || !outside || Boolean(away);

    return (
        <Card as="section" aria-labelledby="stops-title" className="@container">
            <CardHeader
                id="stops-title"
                title="Where it stops"
                icon="network"
                beside
                description={
                    stops ? (
                        stops.asked_at ? (
                            <Time at={stops.asked_at} prefix="asked " />
                        ) : (
                            checkedAt && <Time at={checkedAt} prefix="last check " />
                        )
                    ) : (
                        <span role="status">asking the server…</span>
                    )
                }
            />
            <CardBody>
                <div
                    style={{ '--cols': columns } as CSSProperties}
                    className={cn(
                        'grid grid-cols-[minmax(0,1fr)] @min-[56rem]:grid-cols-[var(--cols)] @min-[56rem]:grid-rows-[auto_auto]',
                        lastFramed ? 'pb-3 @min-[56rem]:pr-[13px] @min-[56rem]:pb-[13px]' : '@min-[56rem]:pb-[13px]',
                    )}
                >
                    <Box part={visitors} style={at(1, 1)} inside={false} />
                    <Line state={line(webServer)} cut={cut(webServer)} style={at(2, 2)} inside={false} last={false} />
                    <Frame
                        name={server.name}
                        href={`/servers/${server.id}`}
                        style={[
                            at(
                                database && !outside ? '3 / 9' : '3 / 7',
                                database && !outside ? '3 / 8' : '3 / 6',
                                '1 / 3',
                            ),
                            at(3, database && !outside ? '3 / 8' : '3 / 6', 1),
                        ]}
                    >
                        {stops?.room && <Room room={stops.room} />}
                    </Frame>
                    <Box part={webServer} style={at(4, 3)} inside />
                    <Line state={line(app)} cut={cut(app)} style={at(5, 4)} inside last={false} />
                    <Box part={app} style={at(6, 5)} inside />
                    {database && (
                        <>
                            <Line state={line(database)} cut={cut(database)} style={at(7, 6)} inside last={outside} />
                            {away && (
                                <Frame
                                    name={away.name}
                                    href={`/servers/${away.id}`}
                                    style={[at('8 / 10', 7, '1 / 3'), at(8, 7, 1)]}
                                />
                            )}
                            <Box part={database} style={at(outside ? 9 : 8, 7)} inside={!outside || Boolean(away)} />
                        </>
                    )}
                </div>
                {stops?.silence && (
                    <p className="mt-3 text-[12px] leading-relaxed text-fg-muted">{NOTES[stops.silence]}</p>
                )}
            </CardBody>
        </Card>
    );
}
