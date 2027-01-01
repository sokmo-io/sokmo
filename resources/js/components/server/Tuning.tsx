import { Link, router, usePage } from '@inertiajs/react';
import { useState, type ReactNode } from 'react';

import { ConfirmButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { FormAlert } from '@/components/FormAlert';
import { ArrowRight, Check, ChevronRight } from '@/components/icons';
import { ShortList } from '@/components/ShortList';
import { StatusMark } from '@/components/StatusLed';
import { Time } from '@/components/Time';
import { useLivePoll } from '@/hooks/useLivePoll';
import { cn } from '@/lib/cn';
import { formatNumber, plural, pluralWord } from '@/lib/format';
import { megabytes } from '@/lib/phpValues';
import { tabHref } from '@/lib/serverParts';
import {
    FEW_NAMES,
    namesOf,
    restarts,
    runStep,
    sayTuning,
    stayWords,
    tunedLook,
    unknownRun,
    visitorsNotice,
} from '@/lib/tuning';
import type { ServerDetail } from '@/types/models';
import type { TuningReport, TuningRun, TuningSite } from '@/types/tuning';

/** Measured once with a test shop, see docs/decisions/0035. No number of the server that the page is about. */
const TEST_PAGE = { php: 29, database: 22, way: 23 };

/** More sites than this make the list of a change the tallest part of the page. */
const MANY = 8;

function activity({ run, plan, back }: TuningReport) {
    const unknown = run && unknownRun(run);
    const running = !unknown && run?.state === 'running';
    const acts = !(unknown && run.unfinished) && (running || plan.length > 0 || back.length > 0);
    const told =
        run && (unknown || run.state !== 'done' || run.sites.some((site) => site.state !== 'done')) ? run : null;
    return { running, acts, told };
}

/** How the server fits its sites, and what can be better. */
export function Tuning({ server, report, manage }: { server: ServerDetail; report: TuningReport; manage: boolean }) {
    const { plan, back, stay, memory, values, problem, postgres } = report;
    const errors = usePage().props.errors as Record<string, string | undefined> | undefined;
    const { running, acts, told } = activity(report);
    useLivePoll(running, 3000, ['tuning']);
    useLivePoll(!running, 60_000, ['tuning'], 'pause');
    const say = sayTuning(report);
    const right = rightValues(values);
    // The measurement is of a site with PHP.
    const compared = !told && plan.some((site) => !restarts(site));
    const changes = !running && (plan.length > 0 || back.length > 0 || stay.length > 0);
    const main = told !== null || changes || Boolean(memory);
    // Without the measurement the left side is short, and with a long list it is tall.
    const wide = plan.length > 0 && !compared && !told && right.length > 0;
    const tall = told !== null && told.sites.length > MANY;
    const side = acts || (right.length > 0 && !wide) || (tall && Boolean(memory));
    const alreadyRight = right.length > 0 && <AlreadyRight rows={right} wide={wide} alone={!acts} />;

    return (
        <>
            <div className="flex min-h-6 items-start gap-2.5 text-[14px] leading-5 text-fg-2">
                <span className="grid h-5 place-items-center">
                    <StatusMark tone={say.tone} />
                </span>
                <p className="min-w-0 flex-1 text-pretty [overflow-wrap:anywhere]" role="status">
                    <strong className="font-semibold text-fg">{say.strong}</strong> {say.rest}
                </p>
            </div>
            <FormAlert title="Couldn’t do that" messages={[errors?.tuning, errors?.sites]} />
            {(main || side) && (
                <div
                    className={cn(
                        // Between a phone and a wide page, the two small cards stand beside each other.
                        'grid min-w-0 gap-3.5 md:max-xl:grid-cols-2',
                        main && side && 'xl:grid-cols-[minmax(0,1fr)_304px]',
                    )}
                >
                    {main && (
                        <div className="contents min-w-0 xl:flex xl:flex-col xl:gap-3.5 xl:[&>:last-child]:grow">
                            {compared && <Processor />}
                            {told && <RunCard run={told} />}
                            {changes && <Changes report={report} />}
                            {memory && !tall && <Memory memory={memory} plan={plan.length > 0} />}
                        </div>
                    )}
                    {side && (
                        <aside className="contents min-w-0 xl:flex xl:flex-col xl:gap-3.5 xl:[&>:last-child]:grow">
                            {acts && (
                                <Act
                                    server={server}
                                    report={report}
                                    manage={manage}
                                    problem={postgres ? problem : null}
                                    className={cn('order-2', right.length === 0 && 'md:max-xl:col-span-2')}
                                />
                            )}
                            {memory && tall && <Memory memory={memory} plan={false} />}
                            {!wide && alreadyRight}
                        </aside>
                    )}
                    {wide && alreadyRight}
                </div>
            )}
        </>
    );
}

function AlreadyRight({ rows, wide, alone }: { rows: Array<[string, string]>; wide: boolean; alone: boolean }) {
    return (
        <Card
            as="section"
            aria-labelledby="right-title"
            className={cn('order-4 md:max-xl:order-3', alone && 'md:max-xl:col-span-2', wide && 'xl:col-span-2')}
        >
            <CardHeader
                id="right-title"
                icon="badge-up"
                title="Already right"
                beside
                description={<span className="nums">{rows.length}</span>}
            />
            <dl
                className={cn(
                    'flex flex-col divide-y divide-line-muted border-t border-line px-4 py-1',
                    wide && 'xl:flex-row xl:gap-10 xl:divide-y-0',
                )}
            >
                {rows.map(([name, value]) => (
                    <div key={name} className="flex flex-1 justify-between gap-3 py-2 text-ui">
                        <dt className="min-w-0 text-fg-2">{name}</dt>
                        <dd className="nums whitespace-nowrap text-fg">{value}</dd>
                    </div>
                ))}
            </dl>
        </Card>
    );
}

function rightValues(values: TuningReport['values']): Array<[name: string, value: string]> {
    const { database_memory: memory, connections, php_processes: processes, php_code_cache: cache } = values;
    return [
        ...(memory !== null ? [['Memory for the database', megabytes(memory)] as [string, string]] : []),
        ...(processes !== null ? [['PHP processes for a site', formatNumber(processes)] as [string, string]] : []),
        ...(cache !== null ? [['PHP code cache', megabytes(cache)] as [string, string]] : []),
        ...(connections !== null ? [['Database connections', formatNumber(connections)] as [string, string]] : []),
    ];
}

interface Part {
    key: string;
    size: number;
    look: string;
}

function Bar({ parts }: { parts: Part[] }) {
    return (
        <span aria-hidden="true" className="flex h-[18px] min-w-0 gap-0.5 overflow-hidden rounded-knob">
            {parts.map(({ key, size, look }) => (
                <i key={key} className={cn('block min-w-0', look)} style={{ flex: `${size} 1 0px` }} />
            ))}
        </span>
    );
}

const Swatch = ({ look }: { look: string }) => (
    <i aria-hidden="true" className={cn('block size-[9px] shrink-0 rounded-[2.5px]', look)} />
);

/** A place in a bar that is not used any more. */
const hatched = 'bg-[repeating-linear-gradient(135deg,var(--color-line-strong)_0_1px,transparent_1px_6px)]';

function Processor() {
    const { php, database, way } = TEST_PAGE;
    const now = php + database + way;
    const then = php + database;
    const used = [
        { key: 'php', size: php, look: 'bg-cell-ok' },
        { key: 'database', size: database, look: 'bg-cell-info' },
    ];
    const rows = [
        { name: 'Now', ms: now, parts: [...used, { key: 'way', size: way, look: 'bg-cell-neutral' }] },
        { name: 'Plan', ms: then, better: true, parts: [...used, { key: 'way', size: way, look: hatched }] },
    ];
    return (
        <Card as="section" aria-labelledby="processor-title" className="order-1 md:max-xl:col-span-2">
            <CardHeader
                id="processor-title"
                icon="cpu"
                title="Processor"
                description="One short page of a test shop, not of this server"
            />
            <div className="flex flex-col gap-3 border-t border-line p-4 pt-3 text-ui">
                <dl className="flex flex-col gap-3.5">
                    {rows.map(({ name, ms, parts, better }) => (
                        <div key={name} className="grid grid-cols-[34px_minmax(0,1fr)_52px] items-center gap-x-3">
                            <dt className="text-fg-muted">{name}</dt>
                            <dd className="contents">
                                <Bar parts={parts} />
                                <span className="nums text-right whitespace-nowrap">
                                    <b className={cn('text-[15px] font-semibold', better && 'text-success-fg')}>{ms}</b>{' '}
                                    <span className="text-[11.5px] text-fg-muted">ms</span>
                                </span>
                            </dd>
                        </div>
                    ))}
                </dl>
                <ul className="flex flex-wrap gap-x-[18px] gap-y-1.5 text-[11.5px] leading-4 text-fg-muted sm:pl-[46px]">
                    {(
                        [
                            ['PHP and web server', 'bg-cell-ok'],
                            ['Database', 'bg-cell-info'],
                            ['Password and encryption between them', 'bg-cell-neutral'],
                        ] as const
                    ).map(([label, look]) => (
                        <li key={label} className="flex items-center gap-[7px]">
                            <Swatch look={look} />
                            {label}
                        </li>
                    ))}
                </ul>
                <p className="text-[12px] leading-4 text-fg-muted sm:pl-[46px]">
                    <span className="nums">{Math.round((1 - then / now) * 100)}%</span> less processor time there. Your
                    pages can differ.
                </p>
            </div>
        </Card>
    );
}

/** One value with its old and its new state, and the sites that keep theirs. */
function Changes({ report: { plan, back, stay } }: { report: TuningReport }) {
    const planned = plan.length > 0;
    const sites = planned ? plan : back;
    const php = sites.some((site) => !restarts(site));
    return (
        <Card as="section" aria-labelledby="changes-title" className="order-1 md:max-xl:col-span-2">
            <CardHeader
                id="changes-title"
                icon="settings"
                title={planned ? 'What changes' : sites.length > 0 ? 'What is in use' : 'Sites that stay as they are'}
            />
            {sites.length > 0 && (
                <div className="grid gap-x-5 gap-y-2 border-t border-line p-4 pt-3 text-ui sm:grid-cols-[190px_minmax(0,1fr)]">
                    <div className="flex min-w-0 flex-col gap-0.5">
                        <h3 className="font-medium text-fg">Way to the database</h3>
                        <code className="font-mono text-[11.5px] leading-4 text-fg-subtle">DATABASE_URL</code>
                    </div>
                    <div className="flex min-w-0 flex-col gap-1.5">
                        <p className="flex flex-wrap items-center gap-x-2.5 gap-y-0.5">
                            {planned && (
                                <>
                                    <span className="text-fg-muted">Network, with password</span>
                                    <ArrowRight size={14} className="text-fg-subtle" aria-label="becomes" />
                                </>
                            )}
                            <strong className="font-semibold text-fg">Direct, on this server</strong>
                        </p>
                        <p className="max-w-[68ch] text-pretty text-fg-muted [overflow-wrap:anywhere]">
                            {php
                                ? 'The database is on the same server, and PHP connects again for every page.'
                                : 'The database is on the same server, so the way over the network is not needed.'}{' '}
                            For <strong className="font-medium text-fg">{namesOf(sites)}</strong>.
                        </p>
                    </div>
                </div>
            )}
            {sites.length > FEW_NAMES && (
                <Fold
                    label={`Show all ${formatNumber(sites.length)} sites`}
                    title={planned ? 'Sites that change' : 'Sites that changed'}
                >
                    {sites.map((site) => (
                        <Row
                            key={site.id}
                            name={site.name}
                            words={planned ? (restarts(site) ? 'Restarts' : 'Reloads') : 'Direct'}
                        />
                    ))}
                </Fold>
            )}
            {stay.length > 0 &&
                (sites.length > 0 ? (
                    <Fold
                        label={`${formatNumber(stay.length)} ${pluralWord(stay.length, 'site stays as it is', 'sites stay as they are')}`}
                        title="Sites that stay as they are"
                    >
                        {stay.map((site) => (
                            <Row key={site.name} name={site.name} words={stayWords[site.why]} />
                        ))}
                    </Fold>
                ) : (
                    <ShortList
                        rows={stay}
                        noun="site"
                        label="Sites that stay as they are"
                        placeholder="Search sites"
                        textOf={(site) => [site.name, '']}
                        className="divide-y divide-line-muted border-t border-line"
                    >
                        {(site) => <Row key={site.name} name={site.name} words={stayWords[site.why]} />}
                    </ShortList>
                ))}
        </Card>
    );
}

function Fold({ label, title, children }: { label: string; title: string; children: ReactNode }) {
    return (
        <details className="group border-t border-line">
            <summary className="focus-inset flex min-h-10 cursor-pointer list-none items-center justify-between gap-3 px-4 text-ui font-medium text-fg-2 hover:bg-hover pointer-coarse:min-h-11 [&::-webkit-details-marker]:hidden">
                {label}
                <ChevronRight
                    size={14}
                    aria-hidden="true"
                    className="ui-chevron shrink-0 text-fg-subtle group-open:rotate-90"
                />
            </summary>
            <ul aria-label={title} className="divide-y divide-line-muted border-t border-line-muted">
                {children}
            </ul>
        </details>
    );
}

function Row({ name, words }: { name: string; words: string }) {
    return (
        <li className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-0.5 px-4 py-2 text-ui">
            <span className="min-w-0 font-medium text-fg [overflow-wrap:anywhere]">{name}</span>
            <span className="text-[12px] leading-4 text-fg-muted">{words}</span>
        </li>
    );
}

/** What a run did with each site. */
function RunCard({ run }: { run: TuningRun }) {
    const running = run.state === 'running' && !unknownRun(run);
    // With many sites, the ones that say something come first.
    const rows = [...run.sites].sort((a, b) => rank(a.state) - rank(b.state));
    return (
        <Card as="section" aria-labelledby="run-title" className="order-1 md:max-xl:col-span-2">
            <CardHeader
                id="run-title"
                icon="network"
                title={running ? 'Sites, one after the other' : 'Last change'}
                description={
                    running ? undefined : (
                        <span className="[overflow-wrap:anywhere]">
                            {run.actor}, <Time at={run.at} />
                        </span>
                    )
                }
            />
            <ShortList
                rows={rows}
                noun="site"
                label="Sites of this change"
                placeholder="Search sites"
                textOf={(site) => [site.name, '']}
                className="divide-y divide-line-muted border-t border-line"
            >
                {(site) => {
                    const look = tunedLook(site.state, run);
                    return (
                        <li key={site.name} className="flex flex-col gap-0.5 px-4 py-2.5 text-ui">
                            <span className="flex flex-wrap items-center justify-between gap-x-4 gap-y-0.5">
                                <span className="min-w-0 font-medium text-fg [overflow-wrap:anywhere]">
                                    {site.name}
                                </span>
                                <span className="flex items-center gap-1.5 text-[12px] leading-4 text-fg-2">
                                    <StatusMark tone={look.tone} />
                                    {look.label}
                                </span>
                            </span>
                            {site.reason && (
                                <span className="max-w-[80ch] text-[12px] leading-4 text-pretty text-fg-muted [overflow-wrap:anywhere]">
                                    {site.reason}
                                </span>
                            )}
                        </li>
                    );
                }}
            </ShortList>
        </Card>
    );
}

const rank = (state: TuningRun['sites'][number]['state']) =>
    ({ unknown: 0, checking: 0, undoing: 0, kept: 1, left: 2, waiting: 3, untouched: 3, done: 4 })[state];

function Memory({ memory, plan }: { memory: NonNullable<TuningReport['memory']>; plan: boolean }) {
    const parts = [
        { key: 'system', size: memory.system, look: 'bg-line-strong', label: 'System, always kept' },
        ...(memory.panel ? [{ key: 'panel', size: memory.panel, look: 'bg-cell-neutral', label: 'Sokmo panel' }] : []),
        {
            key: 'databases',
            size: memory.databases,
            look: 'bg-cell-info',
            label: memory.two ? 'Databases' : 'Database',
        },
        { key: 'sites', size: memory.sites, look: 'bg-cell-ok', label: 'All sites together, at most' },
    ];
    const [figure, unit] = megabytes(memory.total).split(/\s/);
    return (
        <Card
            as="section"
            aria-labelledby="memory-title"
            className="order-3 flex flex-col md:max-xl:order-4 md:max-xl:col-span-2"
        >
            <CardHeader
                id="memory-title"
                icon="memory"
                title="Memory"
                description={plan ? 'The same now and with the plan' : undefined}
            />
            <div className="flex grow flex-col gap-3 border-t border-line p-4 pt-3 text-ui">
                <div className="grid grid-cols-[minmax(0,1fr)_52px] items-center gap-x-3">
                    <Bar parts={parts} />
                    <span className="nums text-right whitespace-nowrap">
                        <b className="text-[15px] font-semibold">{figure}</b>{' '}
                        <span className="text-[11.5px] text-fg-muted">{unit}</span>
                    </span>
                </div>
                <dl className="flex max-h-[120px] grow flex-col justify-between gap-2">
                    {parts.map(({ key, size, look, label }) => (
                        <div key={key} className="flex items-center gap-[7px]">
                            <Swatch look={look} />
                            <dt className="min-w-0 text-fg-muted">{label}</dt>
                            <dd className="nums ml-auto whitespace-nowrap text-fg">{megabytes(size)}</dd>
                        </div>
                    ))}
                </dl>
            </div>
        </Card>
    );
}

/** What a press does, and the two presses. */
/** Which sites change when they go back, and what their visitors notice. The ones that wait longer come first. */
function GoingBack({ sites }: { sites: TuningSite[] }) {
    const groups = [
        { name: 'Restart', words: 'Visitors wait for some seconds', sites: sites.filter(restarts) },
        { name: 'Reload', words: 'Visitors wait a moment at most', sites: sites.filter((site) => !restarts(site)) },
    ].filter((group) => group.sites.length > 0);
    return (
        <>
            <p className="[overflow-wrap:anywhere]">
                {plural(sites.length, 'site')} {pluralWord(sites.length, 'gets its', 'get their')} old address back.
            </p>
            <div
                role="group"
                aria-label="Sites that go back"
                tabIndex={0}
                className="mt-3 max-h-60 divide-y divide-line-muted overflow-y-auto overscroll-contain rounded-lg border border-line"
            >
                {groups.map((group) => (
                    <div key={group.name} className="px-3 py-2.5">
                        <p className="flex flex-wrap items-baseline justify-between gap-x-4">
                            <strong className="font-medium text-fg">
                                {group.name}
                                {sites.length > FEW_NAMES && (
                                    <span className="ml-1.5 font-normal text-fg-muted tabular-nums">
                                        {formatNumber(group.sites.length)}
                                    </span>
                                )}
                            </strong>
                            <span className="text-[12px]">{group.words}</span>
                        </p>
                        <ul aria-label={group.name} className="mt-1 text-fg-2 [overflow-wrap:anywhere]">
                            {group.sites.map((site) => (
                                <li key={site.id}>{site.name}</li>
                            ))}
                        </ul>
                    </div>
                ))}
            </div>
        </>
    );
}

function Act({
    server,
    report,
    manage,
    problem,
    className,
}: {
    server: ServerDetail;
    report: TuningReport;
    manage: boolean;
    problem: string | null;
    className?: string;
}) {
    const { plan, back, changed_since: since, run } = report;
    const [sending, setSending] = useState<'use' | 'back' | null>(null);
    const send = (direction: 'use' | 'back') =>
        router.post(
            `/servers/${server.id}/tuning`,
            // Only what stands here changes. A site that could change since then waits for the next press.
            { direction, sites: (direction === 'use' ? plan : back).map((site) => site.id) },
            { preserveScroll: true, onStart: () => setSending(direction), onFinish: () => setSending(null) },
        );
    if (run?.state === 'running' && !unknownRun(run)) return <Progress run={run} className={className} />;
    const planned = plan.length > 0;
    const can = manage && !problem;
    return (
        <Card as="section" aria-labelledby="act-title" className={className}>
            <CardHeader id="act-title" icon="settings" title={planned ? 'Use this plan' : 'The plan is in use'} />
            <div className="flex flex-col gap-3.5 border-t border-line p-4 pt-3 text-ui text-fg-2">
                <ul className="flex flex-col gap-2.5 [overflow-wrap:anywhere]">
                    {planned ? (
                        <>
                            <Point>The database does not restart</Point>
                            {visitorsNotice(plan).map((line) => (
                                <Point key={line}>{line}</Point>
                            ))}
                            <Point>
                                {plan.length > 1
                                    ? 'Sokmo checks every site. If one stops answering, it gets its old address back and the rest stays as it is'
                                    : 'Sokmo checks the site. If it stops answering, it gets its old address back'}
                            </Point>
                        </>
                    ) : (
                        <Point>
                            {plural(back.length, 'site')} {pluralWord(back.length, 'reaches its', 'reach their')}{' '}
                            database directly
                        </Point>
                    )}
                </ul>
                {can && (
                    <div className="flex flex-col gap-2">
                        {planned && (
                            <Button
                                variant="primary"
                                className="w-full justify-center"
                                loading={sending === 'use'}
                                disabled={sending !== null}
                                onClick={() => send('use')}
                            >
                                Use the plan
                            </Button>
                        )}
                        <ConfirmButton
                            icon="rollback"
                            className="w-full justify-center"
                            question="Go back to the network?"
                            description={<GoingBack sites={back} />}
                            confirmLabel="Go back"
                            confirmVariant="primary"
                            busy={sending === 'back'}
                            disabled={back.length === 0 || sending !== null}
                            onConfirm={() => send('back')}
                        >
                            Go back
                        </ConfirmButton>
                    </div>
                )}
                <p className="text-[12px] leading-4 text-pretty text-fg-muted [overflow-wrap:anywhere]">
                    {problem ? (
                        <>
                            {problem}
                            {server.ssh_user !== 'sokmo' && (
                                <>
                                    {' '}
                                    <Link
                                        href={tabHref(server.id, 'access')}
                                        className="tap-compact text-accent-fg hover:underline"
                                    >
                                        Switch to the Sokmo agent
                                    </Link>
                                </>
                            )}
                        </>
                    ) : !manage ? (
                        'Only an owner or admin can use the plan.'
                    ) : back.length === 0 ? (
                        'After the change, one press brings the old addresses back.'
                    ) : planned ? (
                        `“Go back” brings the old ${pluralWord(back.length, 'address', 'addresses')} back for ${namesOf(back)}.`
                    ) : (
                        'One press brings the old addresses back, one site after the other.'
                    )}
                    {since.length > 0 &&
                        ` ${namesOf(since.map((name) => ({ name })))} got another address since then and ${pluralWord(since.length, 'keeps', 'keep')} it.`}
                </p>
            </div>
        </Card>
    );
}

function Point({ children }: { children: ReactNode }) {
    return (
        <li className="grid grid-cols-[14px_minmax(0,1fr)] gap-x-2.5">
            <span className="grid h-[18px] place-items-center text-success-fg">
                <Check size={14} />
            </span>
            <span className="text-pretty">{children}</span>
        </li>
    );
}

function Progress({ run, className }: { run: TuningRun; className?: string }) {
    const { nth, of } = runStep(run);
    const ready = run.sites.filter((site) => !['waiting', 'checking', 'undoing'].includes(site.state)).length;
    return (
        <Card as="section" aria-labelledby="act-title" className={className}>
            <CardHeader id="act-title" icon="logs" title={run.direction === 'use' ? 'Using the plan' : 'Going back'} />
            <div className="flex flex-col gap-3 border-t border-line p-4 pt-3 text-ui text-fg-2">
                <p className="nums">
                    Site {formatNumber(nth)} of {formatNumber(of)}
                </p>
                <span
                    role="progressbar"
                    aria-label="Sites that are ready"
                    aria-valuenow={ready}
                    aria-valuemin={0}
                    aria-valuemax={of}
                    className="block h-1.5 overflow-hidden rounded-full bg-raised"
                >
                    <i
                        className="block h-full rounded-full bg-cell-ok transition-[width] duration-200 ease-out motion-reduce:transition-none"
                        style={{ width: `${(ready / of) * 100}%` }}
                    />
                </span>
                <p className="text-[12px] leading-4 text-pretty text-fg-muted">
                    You can leave this page. Sokmo goes on by itself.
                </p>
            </div>
        </Card>
    );
}
