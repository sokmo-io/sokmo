import { Commit } from '@/components/Commit';
import { Link } from '@inertiajs/react';
import { useEffect, useState, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Clock, Release, Trash } from '@/components/icons';
import { Spinner } from '@/components/Spinner';
import { StatusMark } from '@/components/StatusLed';
import { Tip } from '@/components/Tip';
import { useNow } from '@/hooks/useNow';
import { useUrlState } from '@/hooks/useUrlState';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { formatList, formatNear, plural } from '@/lib/format';
import { called, canChoose, failing, longerTimes, neededBy, toAdd } from '@/lib/phpExtensions';
import type { MissingExtension, PhpExtension, PhpExtensions, SiteDetail, SitePhp } from '@/types/models';

import { ChangeExtensions, type Change } from './ChangeExtensions';
import { ExtensionMark, MarkTile } from './ExtensionMark';
import { ExtensionPicker } from './ExtensionPicker';
import { quietLink } from './Rows';
import { LongerTime } from './LongerTime';
import { useRetry } from './useRetry';

const code = 'font-mono text-[0.95em] text-fg';

const names = (list: string[]): ReactNode =>
    list.map((name, index) => (
        <span key={name}>
            {index > 0 && (index === list.length - 1 ? ' and ' : ', ')}
            <code className={code}>{name}</code>
        </span>
    ));

/** The PHP extensions of a site: what the app lacks, what the site has, and all others behind one button. */
export function Extensions({
    site,
    version,
    all,
    neighbours,
    changing,
    locked,
}: {
    site: SiteDetail;
    version: string;
    all: PhpExtensions;
    /** The other sites on the server. */
    neighbours: number;
    /** What the running change does. */
    changing?: NonNullable<SitePhp['change']>['extensions'];
    locked: boolean;
}) {
    const roomy = useRoomy();
    const [finding, setFinding] = useState(false);
    const [change, setChange] = useState<Change | null>(null);
    const [longer, setLonger] = useState(false);
    const { retry, sending, refused } = useRetry(site.id);
    // The site's page links here with the ones that the app needs.
    const [asked, setAsked] = useUrlState('add', '');
    const [submitted, setSubmitted] = useState(false);
    useEffect(() => {
        // Inertia can deliver a locked page before the refusal reaches the dialog.
        if (!asked || submitted) return;
        const add = asked.split(',').filter((id) => all.list.some((one) => one.id === id && canChoose(one) && !one.on));
        if (add.length > 0 && !locked) setChange({ add });
        else {
            setChange(null);
            setAsked('');
        }
    }, [asked, all.list, locked, setAsked, submitted]);
    const now = useNow(60_000);
    const until = all.until && Date.parse(all.until) > now ? all.until : undefined;
    const more = until !== undefined && longerTimes(until, now).length > 0;
    const wanted = toAdd(all);
    const add = wanted.filter((id) => all.list.some((one) => one.id === id && one.available));
    const urgent = (one: PhpExtension) => one.failing || wanted.includes(one.id);
    const problems = all.list.filter(urgent);
    const added = all.list.filter((one) => canChoose(one) && one.on && !urgent(one));
    const others = (all.app?.missing ?? []).filter(({ id }) => id === null);
    const always = all.list.filter((one) => one.kind === 'needed' && !urgent(one));

    const buttons = (
        <div className="flex shrink-0 justify-end gap-2 max-sm:px-4 max-sm:pt-1 max-sm:pb-4 max-sm:flex-wrap max-sm:*:flex-auto">
            <Button variant="default" icon="search" aria-haspopup="dialog" onClick={() => setFinding(true)}>
                Find an extension
            </Button>
            {!locked && add.length > 1 && (
                <Button variant="primary" aria-haspopup="dialog" onClick={() => setChange({ add })}>
                    {add.length === 2 ? 'Add both' : `Add all ${add.length}`}
                </Button>
            )}
        </div>
    );

    return (
        <Card as="section" aria-label="PHP extensions">
            <CardHeader
                title="Extensions"
                icon={Release}
                description={<Sentence all={all} site={site} version={version} until={until} />}
                actions={roomy && buttons}
            />
            {problems.length + others.length > 0 && (
                <ul className="grid gap-2 px-4 pb-4">
                    {problems.map((one) => (
                        <Problem
                            key={one.id}
                            one={one}
                            server={site.server_name}
                            by={neededBy(one) ?? all.app?.missing.find(({ id }) => id === one.id)?.by ?? null}
                            version={version}
                            choose={locked ? null : setChange}
                            alone={
                                one.failing ? failing(all).length === 1 : add.length === 1 && failing(all).length === 0
                            }
                            retry={() => retry([one.id])}
                            working={[...(changing?.again ?? []), ...(changing?.added ?? [])].includes(one.called)}
                            sending={sending.includes(one.id)}
                            refused={refused?.ids.includes(one.id) ? refused.why : undefined}
                        />
                    ))}
                    {others.map((one) => (
                        <NotOffered key={one.name} one={one} />
                    ))}
                </ul>
            )}
            {added.length > 0 && (
                <ul
                    className={cn(
                        'grid gap-x-6 gap-y-1 px-4 pb-3',
                        // One or two would hang at the left of three columns.
                        added.length > 1 && 'sm:grid-cols-2',
                        added.length > 2 && added.length !== 4 && 'xl:grid-cols-3',
                        problems.length + others.length > 0 && 'border-t border-line-muted pt-3',
                    )}
                >
                    {added.map((one) => (
                        <Added
                            key={one.id}
                            one={one}
                            server={site.server_name}
                            until={until}
                            choose={locked ? null : setChange}
                            longer={!locked && more && one.kind === 'temporary' ? () => setLonger(true) : null}
                        />
                    ))}
                </ul>
            )}
            <div className="flex items-start gap-x-5 gap-y-2 border-t border-line-muted px-4 py-3 max-sm:hidden">
                <p className="shrink-0 pt-1 text-[12px] leading-4 text-fg-muted">{always.length} on every site</p>
                <ul className="flex min-w-0 flex-wrap gap-1.5">
                    {always.map((one) => (
                        <li
                            key={one.id}
                            className="inline-flex h-6 items-center rounded-full border border-line px-2.5 text-[12px] leading-4 text-fg-2"
                        >
                            {one.name}
                        </li>
                    ))}
                </ul>
            </div>
            {!roomy && buttons}
            <p className="border-t border-line-muted px-4 py-3 text-[12px] leading-4 text-fg-muted sm:hidden">
                {plural(always.length, 'extension')} that Laravel or Sokmo needs {always.length > 1 ? 'are' : 'is'} on
                every site.
            </p>
            <ExtensionPicker
                open={finding && !change}
                close={() => setFinding(false)}
                all={all}
                site={site}
                version={version}
                until={until}
                choose={locked ? null : setChange}
                retry={(id) => {
                    setFinding(false);
                    retry([id]);
                }}
            />
            {longer && until && !locked && (
                <LongerTime site={site} all={all} until={until} close={() => setLonger(false)} />
            )}
            {change && (
                <ChangeExtensions
                    site={site}
                    version={version}
                    all={all}
                    neighbours={neighbours}
                    until={until}
                    change={change}
                    locked={!!asked && locked}
                    onStart={() => setSubmitted(true)}
                    close={(done) => {
                        setChange(null);
                        setSubmitted(false);
                        setAsked('');
                        // The progress stands at the top of the page.
                        if (done) setFinding(false);
                    }}
                />
            )}
        </Card>
    );
}

const problemRow =
    'grid min-w-0 grid-cols-[2.5rem_minmax(0,1fr)_auto] items-center gap-3 rounded-lg border p-3 max-sm:grid-cols-[2.5rem_minmax(0,1fr)]';

const smallName = 'text-[11.5px] leading-4 font-normal text-fg-muted';

function Name({ one }: { one: PhpExtension }) {
    return (
        <h3 className="flex min-w-0 flex-wrap items-baseline gap-x-2 text-[13.5px] leading-5 font-semibold text-fg">
            {one.name}
            {one.called !== one.name && <code className={smallName}>{one.called}</code>}
        </h3>
    );
}

/** One that the app lacks, or that PHP does not load. */
function Problem({
    one,
    server,
    by,
    version,
    choose,
    alone,
    retry,
    sending,
    working,
    refused,
}: {
    one: PhpExtension;
    server?: string;
    by: string | null;
    version: string;
    choose: ((change: Change) => void) | null;
    /** The only one to add or to try again, so its button is the one to press. */
    alone: boolean;
    retry: () => void;
    sending: boolean;
    /** The running change adds or repairs it. Its steps stand at the top of the page. */
    working: boolean;
    /** Why the last press started nothing. */
    refused?: string;
}) {
    const adds = !one.on;
    return (
        <li
            className={cn(
                problemRow,
                one.failing ? 'border-danger-line bg-danger-muted' : 'border-attention-line bg-attention-muted',
            )}
        >
            <MarkTile>
                <ExtensionMark one={one} size={20} />
            </MarkTile>
            <div className="grid min-w-0 gap-0.5">
                <Name one={one} />
                <p className="text-[12px] leading-4 text-pretty [overflow-wrap:anywhere] text-fg-2">
                    {working
                        ? 'Sokmo installs its newest package now and tests it beside the running site.'
                        : one.failing
                          ? 'It is on for this site, but PHP starts without it. Sokmo can install its newest package and test it beside the running site.'
                          : one.available
                            ? one.about
                            : `The server does not have it for PHP ${version}. Another version can have it.`}
                    {by && (
                        <span className="text-fg-muted">
                            {' '}
                            {by === 'composer.json' ? 'Your composer.json asks for it.' : `${by} needs it.`}
                        </span>
                    )}
                </p>
                {one.on && <Others one={one} server={server} />}
                <p role="alert" className="text-[12px] leading-4 text-pretty text-danger-fg empty:hidden">
                    {refused}
                </p>
            </div>
            {working && (
                <p className="flex items-center gap-2 text-[12px] leading-4 text-fg-2 max-sm:col-start-2">
                    <Spinner size={14} />
                    {adds ? 'Adding…' : 'Trying again…'}
                </p>
            )}
            {!working && choose && (one.on || one.available) && (
                <div className="flex gap-2 max-sm:col-span-2 max-sm:*:flex-1">
                    <Button
                        size="sm"
                        variant={adds && alone ? 'primary' : 'default'}
                        aria-haspopup="dialog"
                        aria-label={`${adds ? 'Add' : 'Remove'} ${one.called}`}
                        disabled={sending}
                        onClick={() => choose(adds ? { add: [one.id] } : { remove: [one.id] })}
                    >
                        {adds ? 'Add' : 'Remove'}
                    </Button>
                    {one.failing && (
                        <Button
                            size="sm"
                            variant={alone ? 'primary' : 'default'}
                            icon="refresh"
                            aria-label={`Try ${one.called} again`}
                            loading={sending}
                            loadingText="Starting"
                            onClick={retry}
                        >
                            Try again
                        </Button>
                    )}
                </div>
            )}
        </li>
    );
}

function NotOffered({ one: { name, by } }: { one: MissingExtension }) {
    return (
        <li className={cn(problemRow, 'border-dashed border-line-strong')}>
            <MarkTile>
                <Release size={20} className="text-fg-subtle" />
            </MarkTile>
            <div className="grid min-w-0 gap-0.5 sm:col-span-2">
                <h3 className="text-[13.5px] leading-5 font-semibold [overflow-wrap:anywhere] text-fg">{name}</h3>
                <p className="text-[12px] leading-4 text-pretty [overflow-wrap:anywhere] text-fg-2">
                    Sokmo does not offer it.
                    {by && (
                        <span className="text-fg-muted">
                            {' '}
                            {by === 'composer.json' ? 'Your composer.json asks for it.' : `${by} needs it.`}
                        </span>
                    )}
                </p>
            </div>
        </li>
    );
}

/** The other sites of the server that have it, as the list of sites shows them. */
function Others({ one, server }: { one: PhpExtension; server?: string }) {
    if (!one.others) return null;
    const query = new URLSearchParams({ extension: one.id, ...(server && { server }) });
    return (
        <Link href={`/sites?${query}`} className={`${quietLink} w-fit text-[12px] leading-4`}>
            Used by {plural(one.others, 'other site')} on this server
        </Link>
    );
}

/** One that the site has. */
function Added({
    one,
    server,
    until,
    choose,
    longer,
}: {
    one: PhpExtension;
    server?: string;
    until?: string;
    choose: ((change: Change) => void) | null;
    /** Null when it has no time, or no longer one is left. */
    longer: (() => void) | null;
}) {
    const by = neededBy(one);
    return (
        <li className="flex min-w-0 items-center gap-3 py-1.5">
            <MarkTile>
                <ExtensionMark one={one} size={20} />
            </MarkTile>
            <div className="grid min-w-0 flex-1 gap-0.5">
                <Name one={one} />
                <p className="flex min-w-0 items-start gap-1.5 text-[12px] leading-4 text-fg-muted">
                    <span className="grid h-4 shrink-0 place-items-center">
                        <StatusMark tone="ok" pulse={false} />
                    </span>
                    <span className="min-w-0 [overflow-wrap:anywhere]">
                        <span className="text-fg-2">
                            {one.kind === 'temporary' && until ? `On until ${formatNear(until)}` : 'On'}
                        </span>
                        {by && ` · for ${by}`}
                    </span>
                </p>
                <Others one={one} server={server} />
            </div>
            {longer && (
                <Tip text="Keep it on for longer">
                    <button
                        type="button"
                        aria-haspopup="dialog"
                        aria-label={`Keep ${one.called} on for longer`}
                        onClick={longer}
                        className="ui-press grid h-[26px] w-7 shrink-0 place-items-center rounded-md text-fg-muted hover:bg-hover hover:text-fg pointer-coarse:size-10"
                    >
                        <Clock size={16} aria-hidden="true" />
                    </button>
                </Tip>
            )}
            {choose && (
                <Tip text={`Remove ${one.called}`}>
                    <button
                        type="button"
                        aria-haspopup="dialog"
                        aria-label={`Remove ${one.called}`}
                        onClick={() => choose({ remove: [one.id] })}
                        className="ui-press grid h-[26px] w-7 shrink-0 place-items-center rounded-md text-fg-muted hover:bg-hover hover:text-danger-fg pointer-coarse:size-10"
                    >
                        <Trash size={16} aria-hidden="true" />
                    </button>
                </Tip>
            )}
        </li>
    );
}

/** How the site stands, in one sentence. */
function Sentence({
    all,
    site,
    version,
    until,
}: {
    all: PhpExtensions;
    site: SiteDetail;
    version: string;
    until?: string;
}) {
    const broken = failing(all);
    const { app } = all;
    const wanted = toAdd(all);
    const others = (app?.missing ?? []).filter(({ id }) => id === null).map(({ name }) => name);
    const lacking = all.list.filter((one) => wanted.includes(one.id) && !one.available).map((one) => one.called);
    const who =
        app && !app.live ? (
            <>
                Release <Commit sha={app.sha} repo={site.repository} />
            </>
        ) : (
            'This app'
        );
    const mark = (tone: 'warn' | 'bad', text: ReactNode) => (
        <span className="inline-flex items-start gap-2 text-fg-2">
            <span className="grid h-4 place-items-center">
                <StatusMark tone={tone} pulse={false} />
            </span>
            <span>{text}</span>
        </span>
    );
    if (broken.length > 0) return mark('bad', <>PHP does not load {names(broken.map((one) => one.called))}</>);
    if (lacking.length > 0) {
        return mark(
            'warn',
            <>
                {who} needs {names(lacking)}, which {site.server_name} does not have for PHP {version}
            </>,
        );
    }
    if (wanted.length > 0) {
        return mark(
            'warn',
            <>
                {who} needs {names(called(all, wanted))}
            </>,
        );
    }
    if (others.length > 0) {
        return mark(
            'warn',
            <>
                {who} needs {names(others)}, which Sokmo does not offer
            </>,
        );
    }
    const slow = all.list.filter((one) => one.kind === 'temporary' && one.on).map((one) => one.name);
    if (until && slow.length > 0) {
        return (
            <>
                {formatList(slow)} {slow.length > 1 ? 'are' : 'is'} on until {formatNear(until)}
            </>
        );
    }
    if (!app) return <>Sokmo knows what this app needs after its next deploy</>;
    return <>{app.packages ? 'This app has everything it needs' : 'This app has everything composer.json asks for'}</>;
}
