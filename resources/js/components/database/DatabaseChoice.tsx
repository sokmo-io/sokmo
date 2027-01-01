import { useId, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react';

import { Card, CardHeader } from '@/components/Card';
import { ChoiceBadge } from '@/components/ChoiceBadge';
import { ValidationMessage } from '@/components/Field';
import { Icon } from '@/components/Icon';
import { Alert, ChevronRight, CircleCheck } from '@/components/icons';
import { PartMark, partName } from '@/components/icons/Chips';
import { VersionList } from '@/components/VersionList';
import { cn } from '@/lib/cn';
import {
    NO_BACKUPS,
    extraMemory,
    newDatabaseNames,
    usedBy,
    type AppDatabaseWish,
    type DatabaseCard,
    type NewDatabase,
} from '@/lib/databaseChoice';
import { formatMonth } from '@/lib/format';
import type { DatabaseHost } from '@/types/models';
import type { NewProgram } from '@/types/pages';

/** The light above each logo, in the colour of its program. */
const tints: Record<NewDatabase, string> = {
    mysql: '107 163 207',
    mariadb: '95 169 196',
    postgresql: '81 138 190',
    sqlite: '75 167 220',
};

/** Whether the site has its data on its own server, on another one, or without Sokmo. */
export type DatabasePlace = 'local' | 'server' | 'none';

interface DatabaseChoiceProps {
    site: string;
    /** The logo of the app. */
    app: string;
    wish: AppDatabaseWish;
    cards: DatabaseCard[];
    /** Null: Sokmo makes no database, or none is possible here. */
    value: NewDatabase | null;
    onChange: (kind: NewDatabase) => void;
    /** The server of the database. */
    host?: { name: string; databases?: DatabaseHost };
    /** The database server that was chosen. It can be gone by now. */
    server?: { name: string };
    place: DatabasePlace;
    places: DatabasePlace[];
    onPlace: (place: DatabasePlace) => void;
    /** Chooses among the database servers. */
    picker?: ReactNode;
    /** Names the user of the database. */
    user?: ReactNode;
    /** What Sokmo can add to a server. */
    programs?: NewProgram[];
    version: string | null;
    onVersion: (version: string) => void;
    warning: string | null;
    error?: string;
    versionError?: string;
}

/** The database of a new site: the app, a line to the chosen card, and what that card means for the server. */
export function DatabaseChoice({
    site,
    app,
    wish,
    cards,
    value,
    onChange,
    host,
    server,
    place,
    places,
    onPlace,
    picker,
    user,
    programs,
    version,
    onVersion,
    warning,
    error,
    versionError,
}: DatabaseChoiceProps) {
    const id = useId();
    const chosen = cards.find((card) => card.kind === value);
    const remote = place === 'server';
    /** Where the database is when that is not the usual place. A file is always with the site. */
    const elsewhere =
        place === places[0] || value === 'sqlite'
            ? null
            : place === 'none'
              ? 'No database from Sokmo'
              : server
                ? `On ${server.name}`
                : 'No database server chosen';
    return (
        <Card as="section" aria-labelledby={`${id}-title`} className="@container">
            <CardHeader id={`${id}-title`} title="Database" icon="database" />
            {picker && <div className="px-4 pb-4">{picker}</div>}
            <fieldset
                role="radiogroup"
                aria-labelledby={`${id}-title`}
                aria-describedby={error ? `${id}-error` : undefined}
                aria-invalid={error ? true : undefined}
                className="min-w-0 px-4 pt-0.5 pb-4"
            >
                <Wired
                    count={cards.length}
                    chosen={cards.findIndex((card) => card.kind === value)}
                    app={
                        <>
                            <PartMark part={app} size={20} />
                            <span title={site} className="min-w-0 truncate">
                                {site}
                            </span>
                        </>
                    }
                    says={<Says wish={wish} />}
                >
                    {cards.map((card) => (
                        <Choice
                            key={card.kind}
                            card={card}
                            suggested={card.kind === wish.kind && !card.refusal}
                            checked={card.kind === value}
                            remote={remote}
                            memory={host?.databases?.memory}
                            onChange={() => onChange(card.kind)}
                        />
                    ))}
                </Wired>
                <Elsewhere place={place} places={places} says={elsewhere} onPlace={onPlace} />
                {error && <ValidationMessage id={`${id}-error`}>{error}</ValidationMessage>}
            </fieldset>
            {place === 'none' ? (
                <Fact icon={<Icon name="link" size={20} className="text-fg-2" />} title="No database from Sokmo">
                    Does your app use one somewhere else? Enter its address in the environment of the site. Sokmo does
                    not back it up.
                </Fact>
            ) : (
                chosen && (
                    <>
                        <About
                            card={chosen}
                            host={host}
                            remote={remote}
                            program={programs?.find(({ kind }) => kind === chosen.kind)}
                            version={version}
                            onVersion={onVersion}
                            error={versionError}
                        />
                        {warning && <Note tone="warning">{warning}</Note>}
                        {user && <div className="mx-4 border-t border-line pt-4 pb-4">{user}</div>}
                        {chosen.kind === 'sqlite' && <Note>{NO_BACKUPS} Make your own copies of the data.</Note>}
                    </>
                )
            )}
        </Card>
    );
}

/** What a file of the app says, in its own words. */
function Says({ wish }: { wish: AppDatabaseWish }) {
    const { file, says, reason } = wish;
    return (
        <>
            {file && says && (
                <span className="inline-flex h-[26px] max-w-full min-w-0 items-center gap-[7px] rounded-md border border-line bg-inset px-[9px] text-fg-2">
                    <Icon name="environment" size={14} className="shrink-0 text-fg-muted @max-[19rem]:hidden" />
                    <code title={file} className="min-w-0 truncate font-mono text-[12px]">
                        {file.endsWith('.env.example') ? 'DB_CONNECTION=' : `${file.split('/').at(-1)} `}
                        <strong className="font-medium text-accent-fg">{says}</strong>
                    </code>
                </span>
            )}
            {reason && <span className="min-w-0 text-[12px] leading-4 text-fg-muted">{reason}</span>}
        </>
    );
}

const words = (state: DatabaseCard['state'], remote: boolean) =>
    ({
        ready: `Runs ${remote ? 'there' : 'here'} already`,
        unknown: 'Unknown',
        installing: `Being installed ${remote ? 'there' : 'here'}`,
        new: `New ${remote ? 'there' : 'here'}`,
        file: 'One file',
    })[state];

function Choice({
    card,
    suggested,
    checked,
    remote,
    memory,
    onChange,
}: {
    card: DatabaseCard;
    suggested: boolean;
    checked: boolean;
    remote: boolean;
    memory?: DatabaseHost['memory'];
    onChange: () => void;
}) {
    const { kind, state, refusal } = card;
    const extra = state === 'new' && !refusal ? extraMemory(memory, kind) : null;
    return (
        <label
            data-card
            style={{ '--t': tints[kind] } as CSSProperties}
            className={cn(
                'group/db relative flex min-h-[84px] min-w-0 cursor-pointer overflow-hidden rounded-xl border border-line bg-subtle transition-[border-color,background-color,box-shadow] duration-150 @min-[44rem]:flex-col',
                'hover:border-line-strong has-checked:border-accent-fg has-checked:bg-accent-muted has-checked:shadow-[0_0_0_3px_var(--color-accent-muted)]',
                'has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-(--color-ring)',
                refusal && 'cursor-not-allowed hover:border-line',
            )}
        >
            <input
                type="radio"
                name="database_kind"
                value={kind}
                checked={checked}
                disabled={Boolean(refusal)}
                onChange={onChange}
                className="sr-only"
            />
            <span
                className={cn(
                    'grid w-14 shrink-0 place-items-center border-r border-line bg-sunken transition-colors duration-150 group-has-checked/db:border-accent-line @xs:w-16 @min-[44rem]:h-28 @min-[44rem]:w-full @min-[44rem]:border-r-0 @min-[44rem]:border-b @3xl:h-[104px]',
                    refusal && 'opacity-50',
                )}
            >
                <span className="@min-[44rem]:hidden">
                    <PartMark part={kind} size={kind === 'mysql' ? 30 : 34} />
                </span>
                <span className="hidden @min-[44rem]:block">
                    <PartMark part={kind} size={kind === 'mysql' ? 42 : 46} />
                </span>
            </span>
            <span className="flex min-w-0 flex-1 flex-col justify-center px-3 py-2.5 @min-[44rem]:justify-start @min-[44rem]:px-3.5 @min-[44rem]:pt-3 @min-[44rem]:pb-3.5">
                <span className="flex flex-wrap items-center justify-between gap-x-2 gap-y-1">
                    <span className={cn('text-[15px] leading-5 font-semibold', refusal ? 'text-fg-2' : 'text-fg')}>
                        {newDatabaseNames[kind]}
                    </span>
                    {suggested && (
                        <ChoiceBadge
                            mark="suggested"
                            className="@min-[44rem]:absolute @min-[44rem]:top-[9px] @min-[44rem]:right-[9px] @min-[44rem]:bg-panel"
                        />
                    )}
                </span>
                {refusal ? (
                    <span className="mt-1 text-[12px] leading-4 text-pretty text-fg-muted">{refusal}</span>
                ) : (
                    <>
                        <span className="text-[12px] leading-4 text-fg-muted">
                            {words(state, remote)}
                            {kind === 'sqlite' && ', no backups yet'}
                        </span>
                        {state === 'new' ? (
                            <Extra extra={extra} />
                        ) : (
                            <span className="mt-1 flex items-center gap-1.5 text-[12px] leading-5 text-fg @min-[44rem]:mt-2.5 @min-[44rem]:min-h-[26px]">
                                <CircleCheck size={16} aria-hidden="true" className="shrink-0 text-success-fg" />
                                No extra memory
                            </span>
                        )}
                    </>
                )}
            </span>
        </label>
    );
}

/** What a new program takes, of the memory that is free now. */
function Extra({ extra }: { extra: ReturnType<typeof extraMemory> }) {
    if (!extra) {
        return (
            <span className="mt-1 text-[12px] leading-4 text-fg-muted @min-[44rem]:mt-2.5">
                Its memory shows after the first reading of the server.
            </span>
        );
    }
    return (
        <>
            <span
                aria-hidden="true"
                className="relative mt-[7px] mb-1 block h-2 overflow-hidden rounded-full bg-line @min-[44rem]:mt-3 @min-[44rem]:mb-1.5"
            >
                <i
                    className="absolute inset-y-0 left-0 rounded-full bg-cell-quiet"
                    style={{ width: `${extra.most}%` }}
                />
                <i
                    className="absolute inset-y-0 left-0 min-w-1 rounded-full bg-cell-ok"
                    style={{ width: `${extra.now}%` }}
                />
            </span>
            <span className="flex justify-between gap-1.5 text-[12px] leading-4 whitespace-nowrap text-fg-muted">
                Memory <span className="nums font-medium text-fg">{extra.text}</span>
            </span>
        </>
    );
}

interface Wires {
    paths: string[];
    ends: Array<[number, number]>;
}

/**
 * The app with a line to each card. Beside each other the lines come from above, and under each other from
 * the left, like the folders of a tree. All of them stay, and only the colours change.
 */
function Wired({
    count,
    chosen,
    app,
    says,
    children,
}: {
    count: number;
    chosen: number;
    app: ReactNode;
    says: ReactNode;
    children: ReactNode;
}) {
    const box = useRef<HTMLDivElement>(null);
    const [wires, setWires] = useState<Wires>({ paths: [], ends: [] });

    useLayoutEffect(() => {
        const element = box.current;
        if (!element) return;
        const measure = () => {
            const next = wiresOf(element);
            setWires((now) => (now.paths.join() === next.paths.join() ? now : next));
        };
        measure();
        if (typeof ResizeObserver === 'undefined') return;
        const observer = new ResizeObserver(measure);
        observer.observe(element);
        for (const card of element.querySelectorAll('[data-card]')) observer.observe(card);
        return () => observer.disconnect();
    }, [count]);

    const order = wires.paths.map((_, index) => index).sort((a, b) => Number(a === chosen) - Number(b === chosen));
    const columns = {
        2: '@min-[44rem]:grid-cols-2',
        3: '@min-[44rem]:grid-cols-3',
        4: '@min-[44rem]:grid-cols-4',
    }[count];
    return (
        <div ref={box} className="relative">
            <svg aria-hidden="true" className="pointer-events-none absolute inset-0 z-1 size-full overflow-visible">
                {order.map((index) => (
                    <path
                        key={index}
                        d={wires.paths[index]}
                        fill="none"
                        className={cn(
                            'transition-[stroke] duration-150',
                            index === chosen ? 'stroke-accent-fg stroke-2' : 'stroke-line-strong',
                        )}
                    />
                ))}
                {wires.ends[chosen] && (
                    <circle cx={wires.ends[chosen][0]} cy={wires.ends[chosen][1]} r={4} className="fill-accent-fg" />
                )}
            </svg>
            {/* Under each other, what does not fit beside the app starts at the right of the line. */}
            <div
                className={cn(
                    'mb-3.5 flex flex-wrap items-center gap-x-2.5 gap-y-2 pl-7 @min-[44rem]:mb-[34px] @min-[44rem]:grid @min-[44rem]:pl-0',
                    columns,
                )}
            >
                <span
                    data-app
                    className="-ml-7 inline-flex h-10 max-w-[calc(100%+1.75rem)] min-w-0 items-center justify-center gap-[9px] rounded-xl border border-line-strong bg-raised px-3 text-[14px] font-semibold text-fg @xs:px-4 @min-[44rem]:ml-0 @min-[44rem]:h-[42px] @min-[44rem]:max-w-full"
                >
                    {app}
                </span>
                <span
                    className={cn(
                        'contents @min-[44rem]:flex @min-[44rem]:min-w-0 @min-[44rem]:flex-wrap @min-[44rem]:items-center @min-[44rem]:gap-x-2.5 @min-[44rem]:gap-y-1',
                        count === 3 && '@min-[44rem]:col-span-2',
                        count === 4 && '@min-[44rem]:col-span-3',
                    )}
                >
                    {says}
                </span>
            </div>
            <div className={cn('grid gap-2 pl-7 @min-[44rem]:gap-2.5 @min-[44rem]:pl-0', columns)}>{children}</div>
        </div>
    );
}

function wiresOf(box: HTMLElement): Wires {
    const frame = box.getBoundingClientRect();
    const place = (element: Element) => {
        const at = element.getBoundingClientRect();
        return {
            left: at.left - frame.left,
            top: at.top - frame.top,
            bottom: at.bottom - frame.top,
            // Half a pixel keeps a thin line sharp.
            centre: Math.round(at.left - frame.left + at.width / 2) + 0.5,
        };
    };
    const app = place(box.querySelector('[data-app]')!);
    const cards = [...box.querySelectorAll('[data-card]')].map(place);
    const tree = cards.length > 1 && cards[0].top !== cards[1].top;
    const wires: Wires = { paths: [], ends: [] };
    for (const [index, card] of cards.entries()) {
        if (tree) {
            const x = Math.round(app.left + 13) + 0.5;
            const y = Math.round((card.top + card.bottom) / 2) + 0.5;
            wires.paths.push(`M${x} ${app.bottom}V${y - 8}Q${x} ${y} ${x + 8} ${y}H${card.left}`);
            wires.ends.push([card.left, y]);
            continue;
        }
        const from = app.centre;
        const y = Math.round((app.bottom + card.top) / 2) + 0.5;
        const x = index === 0 ? from : card.centre;
        wires.paths.push(
            index === 0
                ? `M${from} ${app.bottom}V${card.top}`
                : `M${from} ${app.bottom}V${y - 8}Q${from} ${y} ${from + 8} ${y}H${x - 8}Q${x} ${y} ${x} ${y + 8}V${card.top}`,
        );
        wires.ends.push([x, card.top]);
    }
    return wires;
}

const placeWords: Record<DatabasePlace, { label: string; text: string }> = {
    local: { label: 'On the server of the site', text: 'The app and its data stand together.' },
    server: { label: 'On a database server', text: 'One of the same project. Many apps can share it.' },
    none: { label: 'Somewhere else, or none', text: 'You enter its address yourself, or the app needs none.' },
};

/** One row, because most sites do not need it. Closed, it says when the database is not in its usual place. */
function Elsewhere({
    place,
    places,
    says,
    onPlace,
}: {
    place: DatabasePlace;
    places: DatabasePlace[];
    says?: string | null;
    onPlace: (place: DatabasePlace) => void;
}) {
    const [open, setOpen] = useState(place !== places[0]);
    const id = useId();
    const chosen = open ? null : says;
    return (
        <div className="mt-2 ml-7 rounded-xl border border-line @min-[44rem]:mt-2.5 @min-[44rem]:ml-0">
            <button
                type="button"
                aria-expanded={open}
                aria-controls={open ? id : undefined}
                aria-labelledby={`${id}-name`}
                aria-describedby={chosen ? `${id}-chosen` : undefined}
                onClick={() => setOpen(!open)}
                className="flex min-h-12 w-full cursor-pointer items-center gap-2.5 rounded-xl px-3 py-1.5 text-left text-[13px] leading-[17px] font-medium text-fg-2 transition-colors duration-100 hover:bg-hover @min-[44rem]:px-3.5 @3xl:min-h-[42px]"
            >
                <Icon name="link" size={16} className="shrink-0 text-fg-muted" />
                <span className="min-w-0 flex-1">
                    <span id={`${id}-name`} className="block">
                        A database somewhere else, or none
                    </span>
                    {chosen && (
                        <span
                            id={`${id}-chosen`}
                            className="mt-0.5 block text-[12px] leading-4 font-normal [overflow-wrap:anywhere] text-accent-fg"
                        >
                            {chosen}
                        </span>
                    )}
                </span>
                <ChevronRight
                    size={16}
                    aria-hidden="true"
                    className={cn('ui-chevron shrink-0 text-fg-muted', open && 'rotate-90')}
                />
            </button>
            {open && (
                <div id={id} className="grid gap-0.5 border-t border-line p-1">
                    {places.map((one) => (
                        <label
                            key={one}
                            className="flex cursor-pointer items-start gap-2.5 rounded-md px-2.5 py-2.5 transition-colors duration-[120ms] hover:bg-hover has-checked:bg-accent-muted has-focus-visible:outline-2 has-focus-visible:-outline-offset-2 has-focus-visible:outline-(--color-ring)"
                        >
                            <input
                                type="radio"
                                name="database_place"
                                value={one}
                                checked={place === one}
                                onChange={() => onPlace(one)}
                                className="mt-0.5 size-4 shrink-0 accent-accent-fg focus-visible:outline-none"
                            />
                            <span className="min-w-0">
                                <span className="block text-[12.5px] leading-5 font-medium text-fg">
                                    {placeWords[one].label}
                                </span>
                                <span className="block text-[12px] leading-4 text-fg-muted">
                                    {placeWords[one].text}
                                </span>
                            </span>
                        </label>
                    ))}
                </div>
            )}
        </div>
    );
}

function About({
    card,
    host,
    remote,
    program,
    version,
    onVersion,
    error,
}: {
    card: DatabaseCard;
    host?: { name: string };
    remote: boolean;
    program?: NewProgram;
    version: string | null;
    onVersion: (version: string) => void;
    error?: string;
}) {
    const { kind, state } = card;
    const name = newDatabaseNames[kind];
    const mark = <PartMark part={kind} size={kind === 'mysql' ? 24 : 28} />;
    if (state === 'file') {
        return (
            <Fact icon={mark} title="One file for this site">
                It stands beside your releases, in <code className="text-fg-2">shared/database.sqlite</code>, so a
                deploy never replaces it.
            </Fact>
        );
    }
    if (state === 'unknown') return null;
    if (card.program) {
        const { until, used_by } = card.program;
        const where = remote ? 'there' : 'here';
        const uses =
            used_by > 0 ? `Runs ${where} for ${usedBy(card.program)}.` : `Runs ${where}, and no site uses it yet.`;
        return (
            <Fact icon={mark} title={`${partName(kind)} ${card.program.version}`}>
                {state === 'installing'
                    ? `${host?.name} is getting it now. The setup of your site waits for that.`
                    : uses}
                {until && ` Fixes until ${formatMonth(until)}.`}
            </Fact>
        );
    }
    if (!program) return null;
    return (
        <div className="border-t border-line px-4 pt-3.5 pb-4">
            <div className="flex flex-wrap items-baseline justify-between gap-x-2.5 pb-2">
                <span className="text-[13px] font-medium text-fg">{name} version</span>
                <span className="text-[12px] leading-4 text-fg-muted">
                    One for all sites on {remote && host ? host.name : 'this server'}
                </span>
            </div>
            <VersionList
                legend={`${name} version`}
                plain="framed"
                name="database_version"
                value={version}
                options={program.versions.map(({ version, until }) => ({
                    value: version,
                    label: version,
                    until,
                    badge: version === program.suggested ? 'suggested' : undefined,
                }))}
                onChange={onVersion}
                error={error}
            />
            <p className="mt-2.5 text-[12px] leading-4 text-fg-muted">
                Sokmo installs it first, which takes a few minutes. You see each step on the page of the site.
            </p>
        </div>
    );
}

function Fact({ icon, title, children }: { icon: ReactNode; title: string; children: ReactNode }) {
    return (
        <div className="flex items-center gap-3.5 border-t border-line px-4 py-3.5">
            <span className="grid w-9 shrink-0 place-items-center">{icon}</span>
            <span className="min-w-0">
                <span className="block text-[13px] leading-5 font-medium text-fg">{title}</span>
                <span className="block max-w-[34rem] text-[12px] leading-4 text-pretty [overflow-wrap:anywhere] text-fg-muted">
                    {children}
                </span>
            </span>
        </div>
    );
}

function Note({ tone, children }: { tone?: 'warning'; children: ReactNode }) {
    const warning = tone === 'warning';
    return (
        <p
            className={cn(
                'mx-4 mb-4 flex items-start gap-2.5 rounded-xl border px-3.5 py-2.5 text-[12.5px] leading-5 text-fg',
                warning ? 'border-attention-line bg-attention-muted' : 'border-line bg-subtle text-fg-2',
            )}
        >
            {warning ? (
                <Alert size={16} aria-hidden="true" className="mt-0.5 shrink-0 text-attention-fg" />
            ) : (
                <Icon name="backup" size={16} className="mt-0.5 shrink-0 text-fg-muted" />
            )}
            <span className="min-w-0">{children}</span>
        </p>
    );
}
