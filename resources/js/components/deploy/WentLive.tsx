import { Commit } from '@/components/Commit';
import { tile } from '@/components/Tile';
import { Link } from '@inertiajs/react';
import { useState, type ReactNode } from 'react';

import { PackagesUsed } from '@/components/build/PackagesUsed';
import { Button } from '@/components/Button';
import { AnswerHead, Card, CardHeader } from '@/components/Card';
import { Icon } from '@/components/Icon';
import { Skeleton } from '@/components/Skeleton';
import { Time } from '@/components/Time';
import { useNow } from '@/hooks/useNow';
import { cn } from '@/lib/cn';
import { firstLine } from '@/lib/commit';
import {
    commitsTitle,
    failedChecks,
    liveNews,
    noList,
    pathChips,
    sideSpan,
    slowerThanUsual,
    stepLengths,
    togetherSentence,
    unchanged,
    type LiveNews,
} from '@/lib/deployChanges';
import { formatDuration, formatLatency, formatSpan, plural, pluralWord } from '@/lib/format';
import { stepName, type IconName } from '@/lib/status';
import type { DeployChanges, DeploymentDetail, DeploymentStep, HealthSide, PackagesOrigin } from '@/types/models';

const look: Record<LiveNews['tone'], { box: string; ink: string; icon: IconName }> = {
    ok: { box: 'card-face', ink: 'bg-success-muted text-success-fg', icon: 'badge-up' },
    quiet: { box: 'card-face', ink: 'bg-raised text-fg-2', icon: 'clock' },
    warn: {
        box: 'border-attention-line bg-attention-muted',
        ink: 'bg-attention-muted text-attention-fg',
        icon: 'alert',
    },
    bad: { box: 'border-danger-line bg-danger-muted', ink: 'bg-danger-muted text-danger-fg', icon: 'alert' },
};

/** How it goes with this release, in one sentence. */
export function LiveBanner({
    changes,
    down,
    unknown,
    repo,
}: {
    repo?: string;
    changes: DeployChanges;
    down: boolean;
    unknown: boolean;
}) {
    const news = liveNews(changes, useNow(30_000), down, unknown);
    const { box, ink, icon } = look[news.tone];
    const { next } = changes;
    const message = firstLine(next?.message);
    return (
        <section aria-label="This release" className={cn('flex rounded-lg border px-4 py-3.5', box)}>
            <AnswerHead
                className="flex-1 flex-nowrap items-start sm:items-center"
                tile={
                    <span aria-hidden="true" className={cn(tile.md, ink)}>
                        <Icon name={icon} size={18} />
                    </span>
                }
                title={<span suppressHydrationWarning>{news.title}</span>}
            >
                <p className="text-ui leading-5 text-pretty text-fg-2">
                    {next && (
                        <>
                            {message ? (
                                <Link
                                    href={`/deployments/${next.id}`}
                                    className="tap-compact [overflow-wrap:anywhere] text-accent-fg hover:underline"
                                >
                                    {message}
                                </Link>
                            ) : (
                                <Commit href={`/deployments/${next.id}`} repo={repo} sha={next.sha} />
                            )}{' '}
                            took its place.{' '}
                        </>
                    )}
                    {togetherSentence(changes)}
                </p>
            </AnswerHead>
        </section>
    );
}

function ReleaseBox({
    label,
    message,
    sha,
    repo,
    note,
    lit = false,
    href,
}: {
    label: string;
    message: string;
    sha: string;
    repo?: string;
    note?: ReactNode;
    lit?: boolean;
    href?: string | null;
}) {
    const title = firstLine(message);
    const text = <span className="line-clamp-2 [overflow-wrap:anywhere]">{title}</span>;
    return (
        <div
            className={cn(
                'grid min-w-0 content-center gap-1 rounded-lg border px-3.5 py-3',
                lit ? 'border-accent-line bg-accent-muted' : 'border-line bg-subtle',
            )}
        >
            <p className="text-meta text-fg-muted">{label}</p>
            <p className="text-ui leading-[18px] font-semibold text-fg" title={message}>
                {!title ? (
                    <Commit repo={repo} sha={sha} href={href ?? undefined} />
                ) : href ? (
                    <Link href={href} className="tap-compact block hover:underline">
                        {text}
                    </Link>
                ) : (
                    text
                )}
            </p>
            {(title || note) && (
                <p className="nums flex flex-wrap gap-x-1.5 text-[11.5px] leading-4 text-fg-muted">
                    {title && <Commit repo={repo} sha={sha} />}
                    {note && (
                        <span className="whitespace-nowrap md:max-xl:basis-full">
                            {title && (
                                <span aria-hidden="true" className="md:max-xl:hidden">
                                    ·{' '}
                                </span>
                            )}
                            {note}
                        </span>
                    )}
                </p>
            )}
        </div>
    );
}

/** The release from before, what came between, and this one. */
export function ReleasePath({
    deployment,
    changes,
    repo,
}: {
    deployment: DeploymentDetail;
    changes: DeployChanges;
    repo?: string;
}) {
    const { before } = changes;
    return (
        <Card as="section" aria-labelledby="path-title">
            <CardHeader
                id="path-title"
                icon="release"
                title="From the last release to this one"
                actions={
                    changes.compare_url && (
                        <a
                            href={changes.compare_url}
                            target="_blank"
                            rel="noreferrer"
                            className="tap-compact text-accent-fg hover:underline"
                        >
                            Compare on GitHub
                            <span className="sr-only"> (opens in a new tab)</span>
                        </a>
                    )
                }
            />
            <div className="grid border-t border-line-muted px-4 pt-3 pb-3.5 md:grid-cols-[minmax(0,190px)_minmax(0,1fr)_minmax(0,190px)] xl:grid-cols-[minmax(0,230px)_minmax(0,1fr)_minmax(0,230px)]">
                {before ? (
                    <ReleaseBox
                        label="Before"
                        message={before.message}
                        sha={before.sha}
                        repo={repo}
                        href={before.deployment && `/deployments/${before.deployment}`}
                        note={before.live_ms !== null && `live for ${formatSpan(before.live_ms)}`}
                    />
                ) : (
                    <div className="grid content-center gap-1 rounded-lg border border-dashed border-line-strong px-3.5 py-3">
                        <p className="text-meta text-fg-muted">Before</p>
                        <p className="text-ui leading-[18px] font-semibold text-fg">
                            {changes.nothing_before ? 'Nothing was live' : 'Not known'}
                        </p>
                    </div>
                )}
                <div className="relative flex items-center max-md:py-3 max-md:pl-[46px] md:justify-center md:px-4">
                    {/* From box to box: upright on a phone, level on a wide screen. */}
                    <span
                        aria-hidden="true"
                        data-line=""
                        className="absolute bg-line-strong max-md:inset-y-0 max-md:left-6 max-md:w-0.5 md:inset-x-0 md:top-[calc(50%-1px)] md:h-0.5"
                    />
                    <ul className="relative flex flex-wrap gap-2 max-md:gap-1.5 md:justify-center">
                        {pathChips(changes).map((chip) => (
                            <li
                                key={chip.text}
                                className="inline-flex h-8 items-center gap-[7px] rounded-full border border-line-strong bg-raised pr-3 pl-2.5 text-[12.5px] font-medium whitespace-nowrap text-fg"
                            >
                                <Icon name={chip.icon} size={14} className="text-fg-2" />
                                <span className="nums">{chip.text}</span>
                            </li>
                        ))}
                    </ul>
                </div>
                <ReleaseBox
                    label={changes.live ? 'Visitors get this' : 'Visitors got this'}
                    message={deployment.message}
                    sha={deployment.full_sha ?? deployment.sha}
                    repo={repo}
                    lit={changes.live}
                    note={
                        changes.live ? (
                            <Time at={changes.live_from} mode="date" prefix="since " />
                        ) : (
                            changes.live_until && <Time at={changes.live_until} mode="date" prefix="until " />
                        )
                    }
                />
            </div>
        </Card>
    );
}

function Group({
    icon,
    title,
    chip,
    children,
}: {
    icon: IconName;
    title: ReactNode;
    chip?: string;
    children?: ReactNode;
}) {
    return (
        <li className="grid grid-cols-[36px_minmax(0,1fr)] gap-x-3 px-4 py-2.5">
            <span aria-hidden="true" className={cn(tile.md, 'bg-raised text-fg-2')}>
                <Icon name={icon} size={18} />
            </span>
            <div className="min-w-0">
                <div className="flex min-h-9 flex-wrap items-center gap-x-2.5 gap-y-1">
                    <h3 className="nums min-w-0 text-ui leading-[18px] font-semibold text-fg">{title}</h3>
                    {chip && <Mark>{chip}</Mark>}
                </div>
                {children}
            </div>
        </li>
    );
}

function Mark({ children, good = false }: { children: string; good?: boolean }) {
    return (
        <span
            className={cn(
                'inline-flex h-5 shrink-0 items-center rounded-full px-2 text-[11.5px] leading-none whitespace-nowrap',
                good ? 'bg-success-muted text-success-fg' : 'bg-raised text-fg-2',
            )}
        >
            <span className="trim-text">{children}</span>
        </span>
    );
}

/** The first few of a list, and the others behind a button. A long list scrolls in its own box. */
function Few<T>({
    items,
    most,
    what,
    row,
}: {
    items: T[];
    most: number;
    what: string;
    row: (item: T, index: number) => ReactNode;
}) {
    const [all, setAll] = useState(false);
    // A button for one more line takes the place of that line.
    const few = items.length <= most + 1;
    const shown = all || few ? items : items.slice(0, most);
    return (
        <>
            <ul
                tabIndex={all && items.length > 12 ? 0 : undefined}
                aria-label={what}
                className={cn(all && 'max-h-[340px] overflow-y-auto overscroll-contain')}
            >
                {shown.map(row)}
            </ul>
            {!few && (
                <button
                    type="button"
                    aria-expanded={all}
                    onClick={() => setAll((value) => !value)}
                    className="tap-compact flex min-h-7 items-center text-[12px] text-accent-fg hover:underline"
                >
                    {all ? 'Show fewer' : `${items.length - most} more`}
                </button>
            )}
        </>
    );
}

const keyMark = { new: 'New', changed: 'Changed', removed: 'Removed', set: 'New value' } as const;

const shortName = (name: string) => (name.length > 32 ? `${name.slice(0, 31).trimEnd()}…` : name);

function By({ name, agent = false, at }: { name: string; agent?: boolean; at: string }) {
    return (
        <span className="nums text-meta text-fg-muted">
            <span title={name}>{shortName(name)}</span>
            <Time at={at} mode="date" prefix={agent ? ', an AI agent, ' : ', '} />
        </span>
    );
}

const fileKinds = [
    { key: 'app', label: 'app', tone: 'bg-cell-info' },
    { key: 'tests', label: 'test', tone: 'bg-cell-neutral' },
    { key: 'pages', label: 'page', tone: 'bg-mark' },
    { key: 'database', label: 'database', tone: 'bg-fg' },
] as const;
const counted = new Set<string>(['tests', 'pages']);

function Files({ files }: { files: NonNullable<DeployChanges['files']> }) {
    const kinds = fileKinds.filter(({ key }) => files[key] > 0);
    return (
        <Group icon="folder" title={files.more ? 'More than 300 files' : plural(files.total, 'file')}>
            <div aria-hidden="true" className="mt-1.5 flex h-2.5 gap-0.5">
                {kinds.map(({ key, tone }) => (
                    <i key={key} className={cn('min-w-1.5 rounded-[3px]', tone)} style={{ flex: files[key] }} />
                ))}
            </div>
            <ul className="mt-2 flex flex-wrap gap-x-3.5 gap-y-1 text-meta text-fg-muted">
                {kinds.map(({ key, label, tone }) => (
                    <li key={key} className="nums inline-flex items-center gap-1.5">
                        <i aria-hidden="true" className={cn('size-2 rounded-[2px]', tone)} />
                        {files[key]} {counted.has(key) ? pluralWord(files[key], label) : label}
                    </li>
                ))}
            </ul>
        </Group>
    );
}

export function ChangesCard({ changes, repo }: { changes: DeployChanges; repo?: string }) {
    const { migrations, files, keys, php } = changes;
    const missing = noList[changes.source];
    const same = unchanged(changes);
    const unnamed = migrations.count - migrations.names.length;
    return (
        <Card as="section" aria-labelledby="changes-title" className="flex flex-col">
            <CardHeader
                id="changes-title"
                icon="git-branch"
                title="What changed"
                beside
                description={
                    files && files.total > 0 && (files.more ? 'more than 300 files' : plural(files.total, 'file'))
                }
            />
            <ul className="divide-y divide-line-muted border-t border-line-muted">
                {migrations.count > 0 && (
                    <Group
                        icon="database"
                        title={`${plural(migrations.count, 'migration')} ran`}
                        chip="Stays after a roll back"
                    >
                        <Few
                            what="Migrations"
                            items={migrations.names}
                            most={4}
                            row={(name) => (
                                <li key={name} className="flex min-h-7 items-center max-sm:py-1">
                                    <span className="font-mono text-[11.5px] leading-[18px] [overflow-wrap:anywhere] text-fg-2">
                                        {name}
                                    </span>
                                </li>
                            )}
                        />
                        {unnamed > 0 && (
                            <p className="py-1 text-meta text-fg-muted">
                                {migrations.names.length > 0 && 'and '}
                                {plural(unnamed, 'more', 'more')} that the kept output does not name
                            </p>
                        )}
                    </Group>
                )}
                {keys.length > 0 && (
                    <Group icon="env" title={plural(keys.length + changes.more_keys, 'environment key')}>
                        <Few
                            what="Environment keys"
                            items={keys}
                            most={4}
                            row={(key) => (
                                <li key={key.name} className="flex min-h-7 flex-wrap items-center gap-x-2 max-sm:py-1">
                                    <span className="min-w-0 font-mono text-[11.5px] leading-[18px] [overflow-wrap:anywhere] text-fg">
                                        {key.name}
                                    </span>
                                    <Mark good={key.what === 'new'}>{keyMark[key.what]}</Mark>
                                    <By name={key.by} agent={key.agent} at={key.at} />
                                </li>
                            )}
                        />
                        {changes.more_keys > 0 && (
                            <p className="py-1 text-meta text-fg-muted">and {changes.more_keys} more in the diary</p>
                        )}
                    </Group>
                )}
                {php.length > 0 && (
                    <Group icon="php" title={php.length > 1 ? `${php.length} changes of PHP` : 'PHP changed'}>
                        <Few
                            what="Changes of PHP"
                            items={php}
                            most={4}
                            row={(change) => (
                                <li
                                    key={`${change.at}${change.what}`}
                                    className="flex min-h-7 flex-wrap items-center gap-x-2 max-sm:py-1"
                                >
                                    <span className="min-w-0 text-ui leading-[18px] [overflow-wrap:anywhere] text-fg-2">
                                        {change.what}
                                    </span>
                                    <By name={change.by} at={change.at} />
                                </li>
                            )}
                        />
                    </Group>
                )}
                {missing ? (
                    <Group icon={changes.source === 'rollback' ? 'rollback' : 'git-branch'} title={missing.title}>
                        <p className="max-w-[70ch] text-ui leading-[18px] text-pretty text-fg-muted">{missing.why}</p>
                        {changes.source === 'pending' && (
                            <div aria-hidden="true" className="mt-2.5 grid gap-2.5 pb-1">
                                <Skeleton className="w-4/5" />
                                <Skeleton className="w-3/5" />
                            </div>
                        )}
                    </Group>
                ) : (
                    <Group icon="git-branch" title={commitsTitle(changes)}>
                        <Few
                            what="Commits"
                            items={changes.commits}
                            most={4}
                            row={(commit) => (
                                <li
                                    key={commit.sha}
                                    className="grid min-h-7 items-center gap-x-2.5 max-sm:gap-y-2.5 max-sm:py-2.5 sm:grid-cols-[62px_minmax(0,1fr)_auto] pointer-coarse:min-h-11"
                                >
                                    <span className="nums trim-text font-mono text-[11.5px] text-fg-muted max-sm:hidden">
                                        <Commit repo={repo} sha={commit.sha} />
                                    </span>
                                    <span
                                        title={commit.title}
                                        className="trim-text -my-1 truncate py-1 text-ui text-fg"
                                    >
                                        {commit.title || 'No message'}
                                    </span>
                                    <span className="flex min-w-0 items-center gap-1.5 text-meta text-fg-muted sm:pl-2">
                                        <span title={commit.author} className="trim-text -my-1 truncate py-1">
                                            {shortName(commit.author)}
                                        </span>
                                        <span aria-hidden="true" className="sm:hidden">
                                            ·
                                        </span>
                                        <span className="nums trim-text shrink-0 font-mono text-[11.5px] sm:hidden">
                                            <Commit repo={repo} sha={commit.sha} />
                                        </span>
                                    </span>
                                </li>
                            )}
                        />
                    </Group>
                )}
                {files && files.total > 0 && <Files files={files} />}
            </ul>
            {same && (
                <p className="mt-auto border-t border-line-muted px-4 py-3 text-[12px] leading-4 text-fg-muted">
                    {same}
                </p>
            )}
        </Card>
    );
}

/** One bar for each side. The longer one fills the line. */
function Pair({ before, now, live, slower }: { before: number; now: number; live: boolean; slower: boolean }) {
    const most = Math.max(before, now, 1);
    const rows = [
        { name: 'before', ms: before, bar: 'bg-cell-neutral', ink: 'text-fg-muted' },
        { name: live ? 'now' : 'then', ms: now, bar: slower ? 'bg-cell-warn' : 'bg-cell-ok', ink: 'text-fg' },
    ];
    return (
        <dl className="grid gap-1.5">
            {rows.map((row) => (
                <div
                    key={row.name}
                    className={cn(
                        'nums grid grid-cols-[44px_minmax(0,1fr)_60px] items-center gap-2 text-meta',
                        row.ink,
                    )}
                >
                    <dt>{row.name}</dt>
                    <dd aria-hidden="true">
                        <i
                            className={cn('block h-2 min-w-1 rounded-[3px]', row.bar)}
                            style={{ width: `${(row.ms / most) * 100}%` }}
                        />
                    </dd>
                    <dd className="text-right">{formatLatency(row.ms)}</dd>
                </div>
            ))}
        </dl>
    );
}

/** Whether a card has the whole row: always, or only until a column fits beside the changes. */
type Wide = 'always' | 'below-xl';

export function SinceLiveCard({
    health,
    live,
    wide,
}: {
    health: NonNullable<DeployChanges['health']>;
    live: boolean;
    wide: Wide;
}) {
    const { before, now }: { before: HealthSide; now: HealthSide } = health;
    const fine = now.failed === 0;
    // The same line as the banner's: a quarter slower, and enough to notice.
    const slower = before.ms !== null && now.ms !== null && now.ms > before.ms * 1.25 + 10;
    return (
        <Card as="section" aria-labelledby="since-title">
            <CardHeader
                id="since-title"
                icon="health"
                title={live ? 'Since it is live' : 'While it was live'}
                beside
                description={`${sideSpan(now)} against ${sideSpan(before)}`}
            />
            <div
                className={cn(
                    'grid gap-3.5 border-t border-line-muted px-4 pt-3 pb-3.5 text-ui',
                    wide === 'always' ? 'md:grid-cols-2 md:gap-x-10' : 'md:max-xl:grid-cols-2 md:max-xl:gap-x-10',
                )}
            >
                {before.ms !== null && now.ms !== null && (
                    <div className="grid content-start gap-2">
                        <h3 className="leading-5 text-fg">Typical answer time</h3>
                        <Pair before={before.ms} now={now.ms} live={live} slower={slower} />
                    </div>
                )}
                <div className="grid content-start gap-1.5">
                    <h3 className="leading-5 text-fg">Failed checks</h3>
                    <p className="nums flex items-center gap-2 text-[12.5px] leading-5 text-fg-2">
                        <Icon
                            name={fine ? 'badge-up' : 'badge-failed'}
                            size={14}
                            className={fine ? 'text-success-fg' : 'text-danger-fg'}
                        />
                        {failedChecks(before, now, live)}
                    </p>
                </div>
            </div>
        </Card>
    );
}

/** The steps by how long they took. A press on one shows its part of the log. */
export function StepsCard({
    steps,
    lines,
    logOpen,
    onLog,
    onSelect,
    hasLog,
    packages,
    wide,
}: {
    steps: DeploymentStep[];
    lines: number;
    logOpen: boolean;
    onLog: () => void;
    onSelect: (position: number) => void;
    hasLog: (position: number) => boolean;
    packages?: PackagesOrigin[];
    /** On the whole row the steps stand beside each other. */
    wide: Wide;
}) {
    const { ran, long, short, shortMs, usual, skipped } = stepLengths(steps);
    return (
        <Card as="section" aria-labelledby="steps-title" className="flex flex-col">
            <CardHeader
                id="steps-title"
                icon="logs"
                title="Steps"
                beside
                description={usual !== null && `usually ${formatDuration(usual)}`}
            />
            <div className="flex flex-1 flex-col border-t border-line-muted px-4 pt-3 pb-3.5 max-sm:pb-3">
                <div aria-hidden="true" className="flex h-[26px] gap-[3px]">
                    {ran.map((step) => (
                        <i
                            key={step.position}
                            title={`${stepName(step)}, ${formatDuration(step.duration_ms)}`}
                            className={cn(
                                'min-w-[5px] rounded-sm',
                                step.status === 'failed'
                                    ? 'bg-cell-bad'
                                    : long.includes(step)
                                      ? 'bg-cell-ok'
                                      : 'bg-cell-quiet',
                            )}
                            style={{ flex: Math.max(step.duration_ms ?? 0, 1) }}
                        />
                    ))}
                </div>
                <div
                    className={cn(
                        'flex flex-1 flex-col',
                        wide === 'always'
                            ? 'md:mt-3 md:flex-row md:items-center md:gap-x-6'
                            : 'md:max-xl:mt-3 md:max-xl:flex-row md:max-xl:items-center md:max-xl:gap-x-6',
                    )}
                >
                    <ol
                        className={cn(
                            'mt-2 mb-3 flex flex-1 flex-col text-[12.5px] text-fg-2',
                            wide === 'always'
                                ? 'md:my-0 md:flex-row md:flex-wrap md:gap-x-7 md:*:flex-none'
                                : 'md:max-xl:my-0 md:max-xl:flex-row md:max-xl:flex-wrap md:max-xl:gap-x-7 md:max-xl:*:flex-none',
                        )}
                    >
                        {long.map((step) => (
                            <li
                                key={step.position}
                                className="flex max-h-11 min-h-7 flex-1 items-stretch max-lg:min-h-11 pointer-coarse:min-h-11"
                            >
                                <button
                                    type="button"
                                    disabled={!hasLog(step.position)}
                                    onClick={() => onSelect(step.position)}
                                    className="-mx-2 flex min-w-0 flex-1 items-center gap-2 rounded-md px-2 text-left enabled:hover:bg-hover enabled:hover:text-fg"
                                >
                                    <span className="min-w-0 truncate py-1" title={step.label}>
                                        {stepName(step)}
                                    </span>
                                    {step.status === 'failed' && <span className="text-danger-fg">failed</span>}
                                    {slowerThanUsual(step) && (
                                        <span className="nums ml-auto text-meta text-attention-fg">
                                            usually {formatDuration(step.typical_duration_ms)}
                                        </span>
                                    )}
                                    <span className={cn('nums shrink-0 text-fg', !slowerThanUsual(step) && 'ml-auto')}>
                                        {formatDuration(step.duration_ms)}
                                    </span>
                                </button>
                            </li>
                        ))}
                        {short.length > 0 && (
                            <li
                                title={short.map((step) => stepName(step)).join(', ')}
                                className="flex max-h-11 min-h-7 flex-1 items-center justify-between gap-2 text-fg-muted max-lg:min-h-11 pointer-coarse:min-h-11"
                            >
                                <span>{plural(short.length, 'short step')}</span>
                                <span className="nums">{formatDuration(shortMs)}</span>
                            </li>
                        )}
                        {skipped.map((step) => (
                            <li
                                key={step.position}
                                className="flex max-h-11 min-h-7 flex-1 items-stretch text-fg-muted max-lg:min-h-11 pointer-coarse:min-h-11"
                            >
                                <button
                                    type="button"
                                    disabled={!hasLog(step.position)}
                                    onClick={() => onSelect(step.position)}
                                    className="-mx-2 flex min-w-0 flex-1 items-center gap-2 rounded-md px-2 text-left enabled:hover:bg-hover enabled:hover:text-fg"
                                >
                                    <span className="min-w-0 truncate py-1" title={step.label}>
                                        {stepName(step)}
                                    </span>
                                    <span className="ml-auto shrink-0">skipped</span>
                                </button>
                            </li>
                        ))}
                    </ol>
                    {lines > 0 && (
                        <Button
                            variant="default"
                            icon="logs"
                            className={cn('w-full', wide === 'always' ? 'md:w-auto' : 'md:max-xl:w-auto')}
                            onClick={onLog}
                        >
                            {logOpen ? 'Go to the log' : `Open the log, ${plural(lines, 'line')}`}
                        </Button>
                    )}
                </div>
            </div>
            <PackagesUsed packages={packages} />
        </Card>
    );
}
