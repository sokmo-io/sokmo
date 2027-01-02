import type { ReactNode } from 'react';

import { Card, CardHeader } from '@/components/Card';
import { Icon } from '@/components/Icon';
import { Backup, Domain, Team, User } from '@/components/icons';
import { PartMark, ProviderMark } from '@/components/icons/Chips';
import { Time } from '@/components/Time';
import { cn } from '@/lib/cn';
import { initials } from '@/lib/format';
import { groupLook, standingWords } from '@/lib/security';
import type { ServerDetail } from '@/types/models';
import type { SecurityGroup, SecurityPicture, SecurityReport, SecurityStanding, SecurityThing } from '@/types/security';

import { Day, MiddleName, Tick } from './bits';

type Tone = 'go' | 'warn' | 'quiet' | 'no';

const lineTone: Record<Tone, string> = {
    go: 'text-accent-fg',
    warn: 'text-attention-fg',
    quiet: 'text-fg-subtle',
    no: 'layers-dashed text-line-strong',
};

const doorTone: Record<Tone, string> = {
    go: 'border-accent-line bg-panel text-fg font-mono text-[12.5px] font-medium',
    warn: 'border-attention-fg bg-panel text-fg font-mono text-[12.5px] font-medium',
    quiet: 'border-fg-subtle bg-panel text-fg font-mono text-[12.5px] font-medium',
    no: 'border-dashed border-line-strong bg-raised text-[12px] text-fg-muted font-normal',
};

const Line = ({ at, tone }: { at: string; tone: Tone }) => (
    <i data-at={at} aria-hidden="true" className={cn('layers-line', lineTone[tone])} />
);

function Door({ at, tone, children, small }: { at: string; tone: Tone; children: ReactNode; small?: string }) {
    return (
        <span
            data-at={at}
            className={cn(
                'grid h-11 content-center justify-items-center rounded-lg border px-1 leading-4 whitespace-nowrap @max-[599px]/pic:h-10',
                doorTone[tone],
            )}
        >
            {children}
            {small && <span className="font-sans text-[11.5px] leading-3.5 font-normal text-fg-2">{small}</span>}
        </span>
    );
}

function Tile({
    at,
    icon,
    children,
    dashed = false,
    below = false,
}: {
    at: string;
    icon: typeof User;
    children: ReactNode;
    dashed?: boolean;
    /** Its words stand beside it where the picture is tall. */
    below?: boolean;
}) {
    const Mark = icon;
    return (
        <span
            data-at={at}
            className={cn(
                'relative grid size-11 place-items-center rounded-tile border text-fg-2 @max-[599px]/pic:size-9 @max-[599px]/pic:rounded-lg',
                dashed ? 'border-dashed border-line-strong bg-panel text-fg-muted' : 'border-line-strong bg-raised',
            )}
        >
            <Mark size={20} aria-hidden="true" />
            <span
                className={cn(
                    'absolute w-max text-[12px] leading-4 text-fg',
                    '@min-[600px]/pic:top-[calc(100%+6px)] @min-[600px]/pic:left-1/2 @min-[600px]/pic:max-w-[92px] @min-[600px]/pic:-translate-x-1/2 @min-[600px]/pic:text-center',
                    below
                        ? '@max-[599px]/pic:top-1/2 @max-[599px]/pic:left-[calc(100%+10px)] @max-[599px]/pic:-translate-y-1/2'
                        : '@max-[599px]/pic:bottom-[calc(100%+4px)] @max-[599px]/pic:left-1/2 @max-[599px]/pic:-translate-x-1/2',
                )}
            >
                {children}
            </span>
        </span>
    );
}

function Layer({
    group,
    state,
    words,
    children,
}: {
    group: SecurityGroup;
    state: SecurityStanding;
    words: ReactNode;
    children?: ReactNode;
}) {
    const { label, icon } = groupLook(group);
    const warn = state === 'look';
    return (
        <div
            data-at={group}
            className={cn(
                'flex min-w-0 flex-col justify-between gap-2 rounded-xl border bg-panel p-3 @max-[599px]/pic:p-2.5',
                warn ? 'border-attention-fg' : 'border-line-strong',
            )}
        >
            <LayerTitle label={label} icon={icon} state={state} />
            {children && <div className="flex min-w-0 items-center gap-1.5">{children}</div>}
            <p
                title={typeof words === 'string' ? words : undefined}
                className={cn(
                    'line-clamp-3 text-[12px] leading-4 [overflow-wrap:anywhere]',
                    warn ? 'text-attention-fg' : 'text-fg-2',
                )}
            >
                {words}
            </p>
        </div>
    );
}

function LayerTitle({
    label,
    icon,
    state,
}: {
    label: string;
    icon: Parameters<typeof Icon>[0]['name'];
    state: SecurityStanding;
}) {
    return (
        <h3 className="flex min-w-0 items-center gap-2 text-[13px] leading-[18px] font-semibold text-fg">
            <Icon
                name={icon}
                size={16}
                className={state === 'look' ? 'text-attention-fg' : state === 'fine' ? 'text-accent-fg' : 'text-fg-2'}
            />
            <span className="min-w-0 flex-1 whitespace-nowrap">{label}</span>
            <Tick state={state} small />
            <span className="sr-only">{standingWords[state]}</span>
        </h3>
    );
}

/** One thing in a layer: its mark, and where there is room its name and a fact. */
function Chip({
    mark,
    name,
    fact,
    tight = false,
}: {
    mark: ReactNode;
    name: string;
    fact?: ReactNode;
    /** Too little of the name would be left in a small picture. */
    tight?: boolean;
}) {
    return (
        <span
            title={name}
            className={cn(
                'flex h-7 min-w-0 flex-1 items-center gap-[7px] rounded-inner border border-line bg-subtle px-2 text-[12.5px] leading-[18px] text-fg @max-[599px]/pic:size-[26px] @max-[599px]/pic:flex-none @max-[599px]/pic:justify-center @max-[599px]/pic:p-0',
                tight && '@max-[859px]/pic:justify-center',
            )}
        >
            <span className="grid size-[18px] shrink-0 place-items-center overflow-hidden">{mark}</span>
            <span
                className={cn(
                    '-my-1 min-w-0 truncate py-1',
                    tight ? '@max-[859px]/pic:sr-only' : '@max-[599px]/pic:sr-only',
                )}
            >
                {name}
            </span>
            {fact && (
                <span className="ml-auto pl-1 text-[12px] whitespace-nowrap text-fg-muted @max-[859px]/pic:hidden">
                    {fact}
                </span>
            )}
        </span>
    );
}

const More = ({ count }: { count: number }) =>
    count > 0 && (
        <span className="nums flex h-7 shrink-0 items-center rounded-inner border border-line bg-subtle px-2 text-[12px] text-fg-muted @max-[599px]/pic:h-[26px] @max-[599px]/pic:px-1.5">
            +{count}
        </span>
    );

/** All of them when they fit, else some and how many more. */
const some = <T,>(all: T[], most: number, total = all.length) => {
    const shown = total > most ? all.slice(0, most - 1) : all;
    return { shown, more: total - shown.length };
};

/** `PHP 8.4` as its name and its version. */
function program(text: string): { name: string; version?: string; part: string } {
    const [, name, version] = /^(.*?)(?: (\d[\d.]*))?$/.exec(text) ?? [text, text];
    return { name, version, part: name.toLowerCase() };
}

const databases = ['postgresql', 'mysql', 'mariadb'];

/** The server and its layers: who comes in where, and what stands behind it. */
export function SecurityPictureCard({
    server,
    report,
    picture,
    things,
    beside = false,
}: {
    server: ServerDetail;
    report: SecurityReport;
    picture: SecurityPicture;
    things: SecurityThing[];
    /** In the column at the side. */
    beside?: boolean;
}) {
    // An old answer calls nothing fine.
    const state = (group: SecurityGroup): SecurityStanding =>
        report.old && picture.groups[group] !== 'does_not_apply' ? 'not_read' : picture.groups[group];
    const words = (group: SecurityGroup, fine: ReactNode): ReactNode => {
        const own = things.filter((thing) => thing.group === group);
        switch (state(group)) {
            case 'look':
                if (own.length > 1) return `${own.length} things to look at`;
                return own[0]?.kind === 'password_sign_in' ? 'With a password too' : own[0]?.title;
            case 'not_read':
                return report.old ? 'Not known now' : 'Could not be read';
            case 'does_not_apply':
                return group === 'data' ? 'Nothing to back up' : 'None on this server';
            default:
                return fine;
        }
    };
    const programs = picture.programs.map(program);
    const data = programs.filter(({ part }) => databases.includes(part));
    const sites = some(picture.sites, 3, picture.sites_total);
    const people = some(picture.people, 3, picture.people_total);
    const parts = some(programs, 4);
    const open = picture.ports.filter((port) => !port.accepted);
    const door = open[0] ?? picture.ports[0];
    const moreDoors = picture.ports.length + picture.more_ports - 1;
    const wall = things.some((thing) => thing.kind === 'firewall_off');
    // After an old look nobody knows whether these ways are still as they were.
    const go: Tone = report.old ? 'quiet' : 'go';
    const everyone: Tone = door ? (open.length > 0 ? 'warn' : 'quiet') : wall ? 'warn' : 'no';
    const signIn: Tone = state('sign_in') === 'look' ? 'warn' : go;
    const keeps = picture.backups;

    return (
        <Card as="section" aria-labelledby="layers-title" className="@container/pic flex flex-col">
            <CardHeader
                id="layers-title"
                title="What Sokmo looks after"
                icon="server"
                beside
                description={
                    report.looked_at && (
                        <span className={report.old ? 'text-attention-fg' : undefined}>
                            {!beside && <span className="max-sm:hidden">Read from the server </span>}
                            <Time at={report.looked_at} />
                        </span>
                    )
                }
            />
            <div className={cn('layers flex-1', !picture.web && 'layers-data')}>
                <div data-at="frame" className="rounded-xl border border-line-strong bg-inset" />
                <div
                    data-at="wall"
                    className={cn(
                        'border bg-raised',
                        state('network') === 'look' ? 'border-attention-line' : 'border-line-strong',
                    )}
                />
                <div data-at="wall-title">
                    <LayerTitle label="Network" icon="firewall" state={state('network')} />
                </div>
                <p
                    data-at="name"
                    className="flex min-w-0 items-center gap-2 font-mono text-[13px] @max-[599px]/pic:hidden leading-[18px] font-medium text-fg"
                >
                    <ProviderMark provider={server.provider} size={16} />
                    <MiddleName name={server.name} />
                </p>

                {picture.web && (
                    <>
                        <Tile at="visitors" icon={Domain}>
                            Visitors
                        </Tile>
                        <Line at="visitors-door" tone={go} />
                        <Door at="web" tone={go}>
                            80, 443
                        </Door>
                        <Line at="door-sites" tone={go} />
                        <Layer
                            group="sites"
                            state={state('sites')}
                            words={words('sites', 'Each apart, all with HTTPS')}
                        >
                            {sites.shown.length > 0 && (
                                <>
                                    {sites.shown.map((site, index) => (
                                        <Chip
                                            key={index}
                                            name={site.name}
                                            tight={picture.sites_total > 2}
                                            mark={
                                                site.favicon_url ? (
                                                    <img
                                                        src={site.favicon_url}
                                                        alt=""
                                                        width={16}
                                                        height={16}
                                                        className="size-4 rounded-[3px] object-contain"
                                                    />
                                                ) : (
                                                    <Icon name="site" size={16} className="text-fg-2" />
                                                )
                                            }
                                        />
                                    ))}
                                    <More count={sites.more} />
                                </>
                            )}
                        </Layer>
                    </>
                )}

                <Tile at="team" icon={Team}>
                    Your team
                </Tile>
                <Line at="team-door" tone={go} />
                <Door at="ssh" tone={go}>
                    {picture.ssh_port}
                </Door>
                <Line at="door-sign_in" tone={signIn} />
                <Layer group="sign_in" state={state('sign_in')} words={words('sign_in', 'Only with a key')}>
                    {people.shown.length > 0 && (
                        <>
                            {people.shown.map((person) => (
                                <Chip
                                    key={person.name}
                                    name={person.name}
                                    fact={person.used_at && <Day at={person.used_at} />}
                                    mark={
                                        // Below the type scale: two letters have to fit in the circle.
                                        <span className="grid size-[18px] place-items-center rounded-full bg-line-strong text-[8.5px] font-medium text-fg @max-[599px]/pic:bg-transparent @max-[599px]/pic:text-[9.5px]">
                                            {initials(person.name)}
                                        </span>
                                    }
                                />
                            ))}
                            <More count={people.more} />
                        </>
                    )}
                </Layer>

                <Tile at="everyone" icon={User} dashed>
                    Everyone else
                </Tile>
                <Line at="everyone-door" tone={everyone} />
                {door ? (
                    <Door at="other" tone={everyone} small="open">
                        {door.port}
                        {moreDoors > 0 && ` +${moreDoors}`}
                    </Door>
                ) : (
                    <Door at="other" tone={everyone}>
                        {wall ? 'Open' : state('network') === 'not_read' ? 'Not known' : 'Closed'}
                    </Door>
                )}

                {picture.web && <Line at="sites-data" tone={state('data') === 'does_not_apply' ? 'no' : go} />}
                <Layer
                    group="data"
                    state={state('data')}
                    words={words(
                        'data',
                        picture.backup_at ? (
                            <>
                                Backed up <Day at={picture.backup_at} />
                            </>
                        ) : (
                            'Kept safe'
                        ),
                    )}
                >
                    {data.length > 0 &&
                        data
                            .slice(0, 2)
                            .map(({ name, part, version }) => (
                                <Chip
                                    key={part}
                                    name={name}
                                    tight={data.length > 1}
                                    fact={version}
                                    mark={<PartMark part={part} size={16} />}
                                />
                            ))}
                </Layer>
                {keeps && (
                    <>
                        <Line at="data-backup" tone={picture.backup_at ? go : 'no'} />
                        <Tile at="backup" icon={Backup} dashed={!picture.backup_at} below>
                            {picture.backup_at ? 'Backup' : 'No backup yet'}
                            {picture.tested_at && state('data') !== 'look' && (
                                <span className="block text-fg-muted">
                                    tested <Day at={picture.tested_at} />
                                </span>
                            )}
                        </Tile>
                    </>
                )}

                <Layer
                    group="updates"
                    state={state('updates')}
                    words={words(
                        'updates',
                        picture.updated_at ? (
                            <>
                                Newest fixes installed <Day at={picture.updated_at} />
                            </>
                        ) : (
                            'Fixes install by themselves'
                        ),
                    )}
                >
                    {parts.shown.map(({ name, version, part }) => (
                        <Chip
                            key={name + version}
                            name={name}
                            fact={version}
                            mark={<PartMark part={part} size={16} />}
                        />
                    ))}
                    <More count={parts.more} />
                </Layer>
            </div>
        </Card>
    );
}
