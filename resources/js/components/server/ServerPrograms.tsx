import { useForm } from '@inertiajs/react';
import { useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { MemoryLeft, MemoryStrip, MemoryTower, UseBar } from '@/components/database/Memory';
import { Dialog } from '@/components/Dialog';
import { Banner, FormAlert } from '@/components/FormAlert';
import { Icon } from '@/components/Icon';
import { PartMark, partName } from '@/components/icons/Chips';
import { OutputLines } from '@/components/OutputLines';
import { StatusMark } from '@/components/StatusLed';
import { Tiles } from '@/components/PairOrder';
import { VersionList } from '@/components/VersionList';
import { useLivePoll } from '@/hooks/useLivePoll';
import { useNow } from '@/hooks/useNow';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { hasSecondProgram, memoryWith } from '@/lib/databasePrograms';
import { formatChoice, formatGigabytes, formatMonth, formatNumber, plural } from '@/lib/format';
import type { Tone } from '@/lib/status';
import type { DatabaseKind, ServerProgram } from '@/types/models';
import type { ServerPrograms as Programs, ServerShowPageProps } from '@/types/pages';

import { StartButton, StartFailed, useStartDatabase } from './StartDatabase';

type Program = Programs['programs'][number];
type Memory = NonNullable<Programs['memory']>;

/** How long a failed installation stays on the page. */
const FAILED_FOR = 24 * 60 * 60_000;
const ASK = 'add-database-program';

/** Opens the question from somewhere else on the page, or shows why there is none. */
export function askForProgram() {
    const place = document.getElementById(ASK);
    place?.scrollIntoView({ block: 'nearest' });
    if (place instanceof HTMLButtonElement) place.click();
}

/** Whether the page tells how an installation failed. It has the button for another try then. */
function useFailed({ installation, offers }: Programs) {
    const now = useNow(60_000);
    // Without a time nobody knows how it ended, and it stays until the server says that.
    const recent = !installation?.finished_at || now - Date.parse(installation.finished_at) < FAILED_FOR;
    return installation?.state === 'failed' && recent && offers.length > 0 ? installation : null;
}

function stateOf({ running }: Program): [tone: Tone, words: string] | null {
    if (running === null) return null;
    return running ? ['ok', 'Running'] : ['bad', 'Stopped'];
}

/** So few connections are left that somebody should look. */
const almostFull = ({ running, connections, max_connections: most }: Program) =>
    running === true && connections !== null && most !== null && connections >= most * 0.9;

const nameOf = ({ kind, release, version }: Program) => `${partName(kind)} ${release ?? version}`;

export function UnknownProgram({ program }: { program?: ServerProgram | null }) {
    if (program?.state !== 'unknown') return null;
    return (
        <Banner tone="info" title={`${partName(program.kind)} ${program.version} · Unknown`}>
            Update Sokmo to see the state of this program.
        </Banner>
    );
}

/** What the server has beside its PostgreSQL, over the list of databases. The panel can share the server too. */
export function ServerPrograms({ page, onAdd }: { page: ServerShowPageProps; onAdd: (kind: DatabaseKind) => void }) {
    const known = page.database_programs;
    useLivePoll(known?.installation?.state === 'installing', 2000, ['database_programs', 'server', 'lists']);
    return known ? <Known known={known} page={page} onAdd={onAdd} /> : null;
}

function Known({
    known,
    page,
    onAdd,
}: {
    known: Programs;
    page: ServerShowPageProps;
    onAdd: (kind: DatabaseKind) => void;
}) {
    const roomy = useRoomy();
    const failed = useFailed(known);
    const { installation } = known;
    const starting = useStartDatabase(page.server.id);
    // Those that sites use say it on the overview too, with the sites.
    const silent = known.programs
        .filter(({ running, state }) => running === false && state === 'ready')
        .map(({ kind }) => page.stopped?.find((program) => program.kind === kind) ?? { kind, runs: false });
    const memory = whileRunning(known);
    // The one that is being installed has its own card.
    const programs = known.programs.filter(({ state }) => state === 'ready');
    const second = hasSecondProgram(known.programs);
    const running = installation?.state === 'installing' ? installation : null;
    return (
        <>
            <UnknownProgram program={known.programs.find(({ state }) => state === 'unknown')} />
            {failed && (
                <div className="flex flex-col gap-2">
                    <Banner
                        tone="danger"
                        title={
                            failed.finished_at
                                ? `${partName(failed.kind)} ${failed.version} was not installed`
                                : `Sokmo lost the server while ${partName(failed.kind)} ${failed.version} was installed`
                        }
                        actions={
                            <Button id={ASK} size="sm" onClick={() => onAdd(failed.kind)}>
                                Try again
                            </Button>
                        }
                    >
                        {failed.error}
                    </Banner>
                    <OutputLines lines={failed.log} live={false} />
                </div>
            )}
            {silent.length > 0 && known.can_start && (
                <div className="flex flex-col gap-2">
                    {silent.map((program) => (
                        <Banner
                            key={program.kind}
                            tone={page.stopped?.some(({ kind }) => kind === program.kind) ? 'danger' : 'info'}
                            title={`${partName(program.kind)} does not ${program.runs ? 'answer' : 'run'}`}
                            actions={<StartButton program={program} size="sm" start={starting} />}
                        >
                            {page.stopped?.some(({ kind }) => kind === program.kind)
                                ? 'Pages that need data from it fail.'
                                : 'No site uses it.'}
                        </Banner>
                    ))}
                    {starting.failed && <StartFailed server={page.server.id} failed={starting.failed} />}
                </div>
            )}
            {running && (
                <Card as="section" aria-label="Installation" className="flex flex-col gap-3 p-4">
                    <div className="flex items-start gap-3">
                        <span className="grid h-6 w-8 shrink-0 place-items-center">
                            <PartMark part={running.kind} size={20} />
                        </span>
                        <div role="status" className="flex min-w-0 flex-col gap-0.5">
                            <p className="flex items-center gap-2 text-[13px] leading-5 font-medium text-fg">
                                Installing {partName(running.kind)} {running.version}
                                <StatusMark tone="info" />
                            </p>
                            <p className="text-[12px] leading-[18px] text-fg-muted">
                                {running.error ??
                                    `${page.server.role === 'database' ? 'Its databases' : 'Your sites'} keep running. You can leave this page.`}
                            </p>
                        </div>
                    </div>
                    <OutputLines lines={running.log} live />
                </Card>
            )}
            {(second || !!memory?.panel) &&
                (roomy ? (
                    <section
                        aria-label="Database programs"
                        className="grid grid-cols-2 gap-3.5 xl:grid-cols-[repeat(auto-fit,minmax(0,1fr))] xl:auto-cols-fr xl:grid-flow-col"
                    >
                        {programs.map((program) => (
                            <ProgramCard key={program.kind} program={program} memory={memory} />
                        ))}
                        {memory && (
                            <MemoryCard
                                memory={memory}
                                server={page.server.name}
                                className={programs.length === 1 ? undefined : 'max-xl:col-span-2'}
                            />
                        )}
                    </section>
                ) : (
                    <Card as="section" aria-label="Database programs">
                        <ul className="divide-y divide-line-muted">
                            {programs.map((program) => (
                                <ProgramRow key={program.kind} program={program} memory={memory} />
                            ))}
                        </ul>
                        {memory && (
                            <div className="flex flex-col gap-2 border-t border-line-muted px-4 pt-2.5 pb-3.5">
                                <MemoryLeft memory={memory} />
                                <MemoryStrip memory={memory} />
                            </div>
                        )}
                    </Card>
                ))}
        </>
    );
}

const memoryOf = (program: Program, memory: Memory | null) =>
    memory?.programs.find(({ kind }) => kind === program.kind) ?? null;

/** What is here now. A program that is stopped uses nothing, whatever the last reading said. */
function whileRunning({ memory, programs }: Programs): Memory | null {
    const stopped = programs.filter(({ running }) => running === false).map(({ kind }) => kind);
    return (
        memory && {
            ...memoryWith(memory, null),
            programs: memory.programs.map((its) => (stopped.includes(its.kind) ? { ...its, now: null } : its)),
        }
    );
}

function ProgramCard({ program, memory }: { program: Program; memory: Memory | null }) {
    const state = stateOf(program);
    const used = memoryOf(program, memory);
    const { connections, max_connections: most, until, kind } = program;
    return (
        <Card as="article" aria-label={nameOf(program)}>
            <div className="flex items-center gap-3 px-4 pt-3.5 pb-1">
                <span className="grid h-7 shrink-0 place-items-center">
                    <PartMark part={kind} size={22} />
                </span>
                <h3 className="nums min-w-0 flex-1 truncate text-answer text-fg">{nameOf(program)}</h3>
                {state && (
                    <span className="flex items-center gap-1.5 text-[12px] leading-4 text-fg-2">
                        <StatusMark tone={state[0]} />
                        {state[1]}
                    </span>
                )}
            </div>
            <dl className="flex flex-col gap-3 px-4 pt-2.5 pb-4 text-[12.5px] leading-[18px]">
                {used && (
                    <Line name="Memory" value={used.now === null ? `at most ${formatGigabytes(used.most)}` : null}>
                        {used.now !== null && (
                            <Used now={used.now} most={used.most} kind={kind} say={formatGigabytes} />
                        )}
                    </Line>
                )}
                {program.running && connections !== null && most !== null && (
                    <Line name="Connections">
                        {connections > 0 ? (
                            <Used
                                now={connections}
                                most={most}
                                kind={kind}
                                say={formatNumber}
                                full={almostFull(program)}
                            />
                        ) : (
                            <NoneOpen most={most} />
                        )}
                    </Line>
                )}
                {until && <Line name="Gets fixes until" value={formatMonth(until)} />}
            </dl>
        </Card>
    );
}

function Line({ name, value, children }: { name: string; value?: ReactNode; children?: ReactNode }) {
    return (
        <div className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-3 gap-y-1.5">
            <dt className="text-fg-muted">{name}</dt>
            {value && <dd className="nums text-fg">{value}</dd>}
            {children}
        </div>
    );
}

/** The number at the right and its bar under both. */
function Used({
    now,
    most,
    kind,
    say,
    full = false,
}: {
    now: number;
    most: number;
    kind: Program['kind'];
    say: (value: number) => string;
    /** So little is left that somebody should look. */
    full?: boolean;
}) {
    return (
        <>
            <dd className="nums flex items-center gap-1.5 text-fg">
                {full && <StatusMark tone="warn" label="Almost all used" />}
                {say(now)} <span className="text-fg-muted">of {say(most)}</span>
            </dd>
            <dd aria-hidden="true" className="col-span-2">
                <UseBar part={now / most} kind={kind} full={full} />
            </dd>
        </>
    );
}

/** An empty bar would look like something is missing. */
function NoneOpen({ most }: { most: number }) {
    return (
        <dd className="nums flex items-center gap-1.5 text-fg">
            <StatusMark tone="ok" />
            None open <span className="text-fg-muted">· {formatNumber(most)} possible</span>
        </dd>
    );
}

/** On a phone: the name and what it has open at the left, its memory and its fixes at the right. */
function ProgramRow({ program, memory }: { program: Program; memory: Memory | null }) {
    const state = stateOf(program);
    const used = memoryOf(program, memory);
    const { connections, max_connections: most, until, kind } = program;
    const full = almostFull(program);
    return (
        <li className="flex items-center gap-3 px-4 py-3 text-[12px] leading-[18px]">
            <span className="grid h-6 w-8 shrink-0 place-items-center">
                <PartMark part={kind} size={20} />
            </span>
            <div className="min-w-0 flex-1">
                <p className="nums truncate text-[13px] leading-5 font-medium text-fg">{nameOf(program)}</p>
                <p className="flex items-center gap-1.5 text-fg-muted">
                    {state && <StatusMark tone={full ? 'warn' : state[0]} />}
                    {program.running === false || connections === null
                        ? state?.[1]
                        : connections > 0
                          ? full
                              ? `${connections} of ${plural(most ?? 0, 'connection')}`
                              : plural(connections, 'connection')
                          : 'None connected'}
                </p>
            </div>
            <div className="nums shrink-0 text-right">
                {used && (
                    <p className="text-[12.5px] leading-5 text-fg">
                        {used.now === null
                            ? `at most ${formatGigabytes(used.most)}`
                            : `${formatGigabytes(used.now)} of ${formatGigabytes(used.most)}`}
                    </p>
                )}
                {until && <p className="text-fg-muted">until {formatMonth(until)}</p>}
            </div>
        </li>
    );
}

function MemoryCard({ memory, server, className }: { memory: Memory; server: string; className?: string }) {
    return (
        <Card as="article" aria-label={`Memory of ${server}`} className={className}>
            <div className="flex items-center gap-2.5 px-4 pt-3.5 pb-1">
                <span className="grid h-7 place-items-center text-fg-2">
                    <Icon name="memory" size={16} />
                </span>
                <h3 className="flex-1 text-answer text-fg">Memory</h3>
                <span className="nums text-[12px] leading-4 text-fg-muted">{formatGigabytes(memory.total)}</span>
            </div>
            <div className="flex flex-col gap-2.5 px-4 pt-1 pb-4">
                <MemoryLeft memory={memory} />
                <MemoryStrip memory={memory} />
            </div>
        </Card>
    );
}

type Offer = Programs['offers'][number];

/** "MySQL or MariaDB". A server gets one of them. */
const namesOf = (offers: Offer[]) => formatChoice(offers.map(({ kind }) => partName(kind)));

/** The offer of a second program under the databases, and its question. */
export function AddProgram({
    page,
    asked,
    onAsk,
}: {
    page: ServerShowPageProps;
    /** The program that the question is open with, or an empty text. */
    asked: string;
    onAsk: (kind: string) => void;
}) {
    const known = page.database_programs;
    return known?.offers.length ? <Offered known={known} page={page} asked={asked} onAsk={onAsk} /> : null;
}

function Offered({
    known,
    page,
    asked,
    onAsk,
}: {
    known: Programs;
    page: ServerShowPageProps;
    asked: string;
    onAsk: (kind: string) => void;
}) {
    const failed = useFailed(known);
    const { offers } = known;
    const first = offers.find(({ refusal }) => !refusal);
    const beside = known.programs.some(({ kind }) => kind === 'postgresql');
    const row = useRef<HTMLDivElement>(null);
    const open = asked !== '';
    // Each time the question opens it starts with what was asked for.
    const [wasOpen, setWasOpen] = useState(open);
    const [times, setTimes] = useState(0);
    if (open !== wasOpen) {
        setWasOpen(open);
        if (open) setTimes(times + 1);
    }
    // Somebody came here for it.
    useEffect(() => {
        if (open && !first) row.current?.scrollIntoView({ block: 'nearest' });
    }, [open, first]);
    const reasons = [...new Set(offers.flatMap(({ refusal }) => refusal ?? []))];
    return (
        <>
            {!failed && (
                <Card className="flex items-center gap-3 px-4 py-3">
                    <span className="flex shrink-0 items-center gap-2.5">
                        {offers.map(({ kind }) => (
                            <PartMark key={kind} part={kind} size={22} />
                        ))}
                    </span>
                    <div ref={row} id={first ? undefined : ASK} className="min-w-0 flex-1">
                        <p className="text-[13px] leading-5 font-medium text-fg">{namesOf(offers)}</p>
                        {first ? (
                            <p className="text-[12px] leading-[18px] text-fg-muted">
                                {beside ? 'One of them can run here beside PostgreSQL.' : 'One of them can run here.'}
                            </p>
                        ) : (
                            reasons.map((reason) => (
                                <p
                                    key={reason}
                                    className="text-[12px] leading-[18px] [overflow-wrap:anywhere] text-fg-muted"
                                >
                                    {reason}
                                </p>
                            ))
                        )}
                    </div>
                    {first && (
                        <Button
                            id={ASK}
                            aria-haspopup="dialog"
                            aria-label={`Add ${namesOf(offers)}`}
                            onClick={() => onAsk(first.kind)}
                        >
                            Add
                        </Button>
                    )}
                </Card>
            )}
            {first && (
                <Question
                    key={times}
                    known={known}
                    first={offers.find(({ kind, refusal }) => kind === asked && !refusal) ?? first}
                    page={page}
                    beside={beside}
                    open={open}
                    onClose={() => onAsk('')}
                />
            )}
        </>
    );
}

function Question({
    known: { memory: whole, programs, offers },
    first,
    page: { server },
    beside,
    open,
    onClose,
}: {
    known: Programs;
    first: Offer;
    page: ServerShowPageProps;
    beside: boolean;
    open: boolean;
    onClose: () => void;
}) {
    const roomy = useRoomy();
    const [chosen, setChosen] = useState({ kind: first.kind, version: first.suggested });
    const { kind, suggested, versions } = offers.find((offer) => offer.kind === chosen.kind) ?? first;
    const { version } = chosen;
    const form = useForm({});
    const name = partName(kind);
    const memory = whole && memoryWith(whole, kind);
    const errors = form.errors as Record<string, string | undefined>;
    function submit(event: FormEvent) {
        event.preventDefault();
        form.transform(() => ({ kind, version }));
        form.post(`/servers/${server.id}/databases`, { preserveScroll: true, onSuccess: onClose });
    }
    return (
        <Dialog
            open={open}
            onClose={onClose}
            locked={form.processing}
            title={`Add ${namesOf(offers)} to ${server.name}`}
            description={
                <p>
                    Sokmo installs it {beside ? 'beside PostgreSQL' : 'on this server'}, and{' '}
                    {server.role === 'database'
                        ? 'the databases on it keep running.'
                        : 'every site keeps running with the database it has.'}
                </p>
            }
            className={memory ? 'w-[min(840px,calc(100vw-2rem))]' : 'w-[min(520px,calc(100vw-2rem))]'}
        >
            <form onSubmit={submit} className="flex flex-col gap-4">
                <div className={memory && roomy ? 'grid grid-cols-[minmax(0,1fr)_292px] gap-6' : 'flex flex-col gap-5'}>
                    <div className="@container flex min-w-0 flex-col gap-4">
                        <Tiles
                            legend="Program"
                            name="kind"
                            options={offers.map((offer, index) => ({
                                value: offer.kind,
                                mark: <PartMark part={offer.kind} size={24} />,
                                suggested: index === 0 && !offer.refusal,
                                refusal: offer.refusal,
                            }))}
                            value={kind}
                            onChange={(next) => {
                                form.clearErrors();
                                const offer = offers.find((offer) => offer.kind === next);
                                if (offer) setChosen({ kind: next, version: offer.suggested });
                            }}
                        >
                            <p className="text-[12px] leading-[18px] text-fg-muted">
                                A server has one of the two, in one version.
                            </p>
                        </Tiles>
                        <VersionList
                            legend={`${name} version`}
                            name="version"
                            value={version}
                            onChange={(version) => setChosen({ kind, version })}
                            autoFocus
                            options={versions.map(({ version, until }) => ({
                                value: version,
                                label: version,
                                until,
                                badge: version === suggested ? 'suggested' : undefined,
                            }))}
                            error={errors.version}
                        />
                        {roomy && (
                            <Beside server={server.name} programs={programs} added={`${name} ${version}`} kind={kind} />
                        )}
                    </div>
                    {memory && (
                        <section
                            aria-label={`Memory of ${server.name} with ${name}`}
                            className="flex min-w-0 flex-col gap-2"
                        >
                            <p className="flex items-baseline justify-between gap-3 text-[12.5px] leading-[18px] font-medium text-fg">
                                Memory with {name}
                                <span className="nums font-normal text-fg-muted">{formatGigabytes(memory.total)}</span>
                            </p>
                            <MemoryLeft memory={memory} />
                            {roomy ? <MemoryTower memory={memory} /> : <MemoryStrip memory={memory} />}
                        </section>
                    )}
                </div>
                <FormAlert messages={[errors.kind]} />
                <ActionBar cancel={onClose} busy={form.processing}>
                    <Button type="submit" variant="primary" loading={form.processing}>
                        Add {name} {version}
                    </Button>
                </ActionBar>
            </form>
        </Dialog>
    );
}

/** The server as it will be: what is there, and the new one beside it. */
function Beside({
    server,
    programs,
    added,
    kind,
}: {
    server: string;
    programs: Program[];
    added: string;
    kind: Program['kind'];
}) {
    const there = programs.filter(({ state }) => state === 'ready');
    return (
        <div
            aria-hidden="true"
            className="mt-auto flex flex-col gap-3 rounded-lg border border-dashed border-line-strong p-3"
        >
            <p className="flex min-w-0 items-center gap-2 text-[12px] leading-4 text-fg-2">
                <Icon name="server" size={14} className="shrink-0 text-fg-muted" />
                <span className="-my-1 truncate py-1">{server}</span>
            </p>
            <div className="grid auto-cols-fr grid-flow-col gap-3">
                {there.map((program) => (
                    <Tile key={program.kind} kind={program.kind} name={`${partName(program.kind)} ${program.version}`}>
                        Keeps running
                    </Tile>
                ))}
                <Tile kind={kind} name={added} fresh>
                    New
                </Tile>
            </div>
        </div>
    );
}

function Tile({
    kind,
    name,
    fresh = false,
    children,
}: {
    kind: Program['kind'];
    name: string;
    fresh?: boolean;
    children: ReactNode;
}) {
    return (
        <div
            className={cn(
                'flex flex-col items-center gap-2 rounded-lg border px-2 py-3 text-center',
                fresh ? 'border-accent-line bg-accent-muted' : 'border-line bg-subtle',
            )}
        >
            <span className="grid h-7 place-items-center">
                <PartMark part={kind} size={24} />
            </span>
            <span className="flex flex-col">
                <span className="nums text-[12.5px] leading-[18px] font-medium text-fg">{name}</span>
                <span className={cn('text-[11.5px] leading-4', fresh ? 'text-accent-fg' : 'text-fg-muted')}>
                    {children}
                </span>
            </span>
        </div>
    );
}
