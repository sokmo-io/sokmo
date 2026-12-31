import { Link, usePage } from '@inertiajs/react';
import { Fragment, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { GuideLink } from '@/components/GuideLink';
import { partName, providerName } from '@/components/icons/Chips';
import { Reaction, WentDown, Who } from '@/components/notifications/Outages';
import { onHold, waitingName } from '@/components/ServerUpdates';
import { Time } from '@/components/Time';
import { usePermissions } from '@/hooks/usePermissions';
import { StatusMark } from '@/components/StatusLed';
import { cn } from '@/lib/cn';
import type { GuideName } from '@/lib/guides';
import { formatBytes, formatLatency, formatList, formatNumber, formatPercent, plural, pluralWord } from '@/lib/format';
import { tabHref } from '@/lib/serverParts';
import { siteTabHref } from '@/lib/siteParts';
import { partsAreOld, restartsNeeded } from '@/lib/serverRestarts';
import { checkTitle, type ServerAnswer, type ServerTrouble } from '@/lib/serverState';
import { siteCellState } from '@/lib/siteState';
import { tidyNote } from '@/lib/status';
import type { SiteUnit } from '@/types/models';
import type { ServerShowPageProps, StoppedDatabase } from '@/types/pages';

import type { FixKind } from './FixDialog';
import { StartButton, StartFailed, useStartDatabase } from './StartDatabase';

const NAMED = 3;
const link = 'tap-compact text-accent-fg hover:underline [overflow-wrap:anywhere]';

/** Where its problem is explained: a failed deploy with the deploys, the rest on the site's overview. */
const problemHref = (site: SiteUnit) =>
    siteTabHref(site.id, siteCellState(site) === 'failed' ? 'deployments' : 'overview');

/** What a person can look up when Sokmo cannot repair it. */
export const guideFor: Partial<Record<ServerTrouble, GuideName>> = {
    silent: 'server-silent',
    database: 'database-stopped',
    disk: 'disk-full',
};

/** The list of sites with only the ones that the answer speaks of. Two kinds at once stand on top of the whole list. */
const listFilter: Partial<Record<ServerTrouble, string>> = {
    down: '?status=down',
    slow: '?status=slow',
    failed: '?status=failed-deploy',
};

function Names({ sites, detail }: { sites: SiteUnit[]; detail?: (site: SiteUnit) => string | undefined }) {
    const rest = sites.length - NAMED;
    return (
        <>
            {sites.slice(0, NAMED).map((site, i) => (
                <Fragment key={site.id}>
                    {i > 0 && ', '}
                    <Link href={problemHref(site)} className={link}>
                        {site.name}
                    </Link>
                    {detail?.(site) && ` ${detail(site)}`}
                </Fragment>
            ))}
            {rest > 0 && ` and ${formatNumber(rest)} more`}
        </>
    );
}

/** Which sites need a program that does not answer, and how they are now. */
function Needed({ program, named }: { program: StoppedDatabase; named: boolean }) {
    const { kind, since, sites, used_by: all, down } = program;
    const rest = all - sites.length;
    return (
        <span className="block">
            {named && `${partName(kind)}: no`}
            {!named && 'No'} connections <Time at={since} prefix="since " focusable />.{' '}
            {sites.map((site, i) => (
                <Fragment key={site.id}>
                    {i > 0 && (rest === 0 && i === sites.length - 1 ? ' and ' : ', ')}
                    <Link href={siteTabHref(site.id, 'overview')} className={link}>
                        {site.name}
                    </Link>
                </Fragment>
            ))}
            {rest > 0 && ` and ${formatNumber(rest)} more`} {pluralWord(all, 'needs', 'need')} it.{' '}
            {down === all
                ? `${all === 1 ? 'It is' : all === 2 ? 'Both are' : `All ${formatNumber(all)} are`} down.`
                : `${down > 0 ? `${formatNumber(down)} ${pluralWord(down, 'is', 'are')} down. ` : ''}Pages that need data fail, also on a site that is up.`}
        </span>
    );
}

/** What waits, in the words of the updates tab. Ordinary packages are left to a person and are no news. */
function Waiting({ updates, serverId }: Pick<ServerShowPageProps, 'updates'> & { serverId: string }) {
    const fixes = updates?.waiting.filter((update) => update.fix) ?? [];
    const named = (some: typeof fixes) => {
        const names = some.slice(0, NAMED).map(waitingName);
        if (some.length > NAMED) names.push(`${formatNumber(some.length - NAMED)} more`);
        const one = some.length === 1 && (some[0].packages === 1 || Boolean(some[0].release));
        return {
            one,
            names: (
                <Link href={tabHref(serverId, 'updates')} className={link}>
                    {formatList(names)}
                </Link>
            ),
        };
    };
    const byItself = fixes.filter((update) => update.installer === 'server');
    const byHand = fixes.filter((update) => update.installer === 'person' && !onHold(update));
    const heldBack = fixes.filter(onHold);
    const unknown = fixes.filter((update) => update.installer === null);
    const [server, person, held, other] = [named(byItself), named(byHand), named(heldBack), named(unknown)];
    return (
        <>
            {byItself.length > 0 && (
                <>
                    {' '}
                    {server.names} {server.one ? 'waits' : 'wait'}. The server installs {server.one ? 'it' : 'them'} by
                    itself, within about a day.
                </>
            )}
            {byHand.length > 0 && (
                <>
                    {' '}
                    {person.names} {person.one ? 'waits' : 'wait'} for you to install {person.one ? 'it' : 'them'}.
                </>
            )}
            {heldBack.length > 0 && (
                <>
                    {' '}
                    {held.names} {held.one ? 'waits' : 'wait'} because of a package on hold.
                </>
            )}
            {unknown.length > 0 && (
                <>
                    {' '}
                    {other.names} {other.one ? 'waits' : 'wait'}.
                </>
            )}
        </>
    );
}

/** How the server is, in one sentence, why, and the one thing to do about it. */
export function Answer({
    answer,
    page,
    onFix,
}: {
    answer: ServerAnswer;
    page: ServerShowPageProps;
    onFix: (kind: FixKind) => void;
}) {
    const {
        server,
        sites,
        metrics,
        disk,
        updates,
        outage,
        metric_limits: limits,
        can_manage: manage,
        stopped = [],
    } = page;
    const { deploy: canReact } = usePermissions();
    const { trouble, sites: about } = answer;
    const latest = metrics?.latest;
    const down = sites.filter((site) => site.status === 'down').length;
    const waiting = sites.filter((site) => site.status === 'waiting').length;
    const unchecked = sites.some((site) => site.status === 'unchecked' || site.status === 'unknown');
    const restart = restartsNeeded(page);
    const starting = useStartDatabase(server.id, usePage().flash?.not_started);
    const provider = server.provider !== 'custom' && providerName(server.provider);
    const openSites =
        about.length === 1 ? (
            <Button href={problemHref(about[0])} variant="primary">
                {trouble === 'failed' ? 'See its deploys' : 'Open the site'}
            </Button>
        ) : (
            <Button href={tabHref(server.id, 'sites') + ((trouble && listFilter[trouble]) ?? '')} variant="primary">
                See the sites
            </Button>
        );

    const restartLine = (start: string) =>
        restart.server && (
            <>
                {start}{' '}
                <Link href={tabHref(server.id, 'updates')} className={link}>
                    restart
                </Link>{' '}
                to use its last updates
                {restart.byItself && ', and does it by itself at night'}.
            </>
        );
    let detail: ReactNode;
    let actions: ReactNode = null;
    switch (trouble) {
        case 'silent':
            detail = (
                <>
                    <Time at={server.unreachable_since} mode="datetime" prefix="Since " focusable />.{' '}
                    {server.metrics_error && `${server.metrics_error.replace(/\.?$/, '.')} `}
                    {sites.length > 0 &&
                        (down > 0 || !unchecked) &&
                        (down > 0
                            ? `${formatNumber(down)} of its ${plural(sites.length, 'site')} ${pluralWord(down, 'is', 'are')} down. `
                            : `${sites.length === 1 ? 'Its site is' : 'None of its sites is'} ${sites.length === 1 ? 'not ' : ''}down. `)}
                    {outage?.kind === 'server' && <Who outage={outage} />}
                    <span className="mt-1 block text-fg-2">
                        Check first that it runs{provider && ` at ${provider}`}, and that its firewall lets Sokmo in on
                        port {server.ssh_port ?? 22}.
                    </span>
                </>
            );
            actions = outage?.kind === 'server' && canReact && <Reaction outage={outage} size="md" />;
            break;
        case 'database':
            detail = (
                <>
                    {stopped.map((program) => (
                        <Needed key={program.kind} program={program} named={stopped.length > 1} />
                    ))}
                    {disk?.almost_full && (
                        <span className="mt-1 block text-fg-2">
                            The disk is {formatPercent(disk.used_percent)} full, and a full disk stops a database.
                            {manage && (
                                <>
                                    {' '}
                                    <button
                                        type="button"
                                        className={link}
                                        aria-haspopup="dialog"
                                        onClick={() => onFix('disk')}
                                    >
                                        Make room
                                    </button>{' '}
                                    before you start it.
                                </>
                            )}
                        </span>
                    )}
                    {outage?.kind === 'database' && <Who outage={outage} />}
                </>
            );
            actions = (
                <>
                    {outage?.kind === 'database' && canReact && <Reaction outage={outage} size="md" quiet />}
                    {manage &&
                        stopped.map((program, index) => (
                            <StartButton
                                key={program.kind}
                                program={program}
                                primary={index === stopped.length - 1}
                                size="md"
                                start={starting}
                            />
                        ))}
                </>
            );
            break;
        case 'address': {
            const names = restart.databases.filter(({ why }) => why === 'address').map(({ kind }) => partName(kind));
            const addresses = new Set(restart.databases.flatMap((one) => (one.why === 'address' ? one.addresses : [])));
            detail = `Sites that use ${addresses.size > 1 ? 'these addresses' : 'this address'} cannot connect. A restart of ${formatList(names)} helps.`;
            actions = manage && (
                <Button href={tabHref(server.id, 'updates')} variant="primary">
                    See the restart
                </Button>
            );
            break;
        }
        case 'disk': {
            const free = Math.min(
                ...[latest?.root_free_bytes, latest?.home_same_fs === false ? latest.home_free_bytes : null].filter(
                    (bytes): bytes is number => typeof bytes === 'number',
                ),
            );
            detail = (
                <>
                    {Number.isFinite(free) && `${formatBytes(free)} is left. `}
                    {(disk?.grew_bytes ?? 0) > 0 &&
                        `The last ${plural(disk?.over_days ?? 0, 'day')} added ${formatBytes(disk?.grew_bytes)}${disk?.full_at ? '; the date assumes it goes on like that' : ''}. `}
                    A full disk stops sites and databases.
                    {about.length > 0 && (
                        <>
                            {' '}
                            <Names sites={about} /> {pluralWord(about.length, 'is', 'are')} down.
                        </>
                    )}
                </>
            );
            actions = manage && (
                <Button variant="primary" onClick={() => onFix('disk')} aria-haspopup="dialog">
                    Get the disk usage command
                </Button>
            );
            break;
        }
        case 'down':
            detail =
                about.length === 1 ? (
                    <>
                        <Names sites={about} />
                        {about[0].note && `: ${tidyNote(about[0].note)}`}
                    </>
                ) : (
                    <Names sites={about} />
                );
            actions = openSites;
            break;
        case 'alerts': {
            const over = (
                [
                    ['CPU load', latest?.cpu_percent, limits?.cpu],
                    ['Memory', latest?.mem_used_percent, limits?.memory],
                    ['Disk', latest?.disk_used_percent, limits?.disk],
                ] as const
            ).filter(([name]) => server.open_alerts?.includes(name));
            detail = over
                .map(([name, now, limit]) =>
                    [
                        `${name} ${typeof now === 'number' ? `is at ${formatPercent(now)}` : 'was too high'}`,
                        limit ? `the limit is ${formatPercent(limit)}` : null,
                    ]
                        .filter(Boolean)
                        .join(', '),
                )
                .map((line) => `${line}.`)
                .join(' ');
            actions = manage && (
                <Button href={`${tabHref(server.id, 'settings')}#limits`} variant="default">
                    Change the limit
                </Button>
            );
            break;
        }
        case 'slow':
        case 'failed':
        case 'mixed':
            // The sentence names a single site.
            detail =
                about.length === 1 ? (
                    trouble === 'slow' ? (
                        `It answers in ${formatLatency(about[0].response_ms)}.`
                    ) : (
                        about[0].note && tidyNote(about[0].note)
                    )
                ) : (
                    <Names
                        sites={about}
                        detail={(site) => {
                            if (trouble === 'failed') return undefined;
                            if (siteCellState(site) === 'failed') return 'has a failed deploy';
                            return `answers in ${formatLatency(site.response_ms)}`;
                        }}
                    />
                );
            actions = openSites;
            break;
        case 'stale':
            detail = `Sokmo reads a server every 5 minutes. The numbers below are the last it got${server.metrics_error ? `, because of this: ${server.metrics_error.replace(/\.?$/, '.')}` : '.'}`;
            break;
        default:
            detail = (
                <>
                    {waiting > 0 &&
                        `${plural(waiting, 'site')} ${pluralWord(waiting, 'waits for its', 'wait for their')} first deploy. `}
                    {restartLine('It needs a')}
                    {restart.server && !restart.byItself && ' Until then its programs run the old versions.'}
                    {!restart.server && partsAreOld(restart) && (
                        <>
                            Some programs still run the version from before an update.{' '}
                            <Link href={tabHref(server.id, 'updates')} className={link}>
                                See what to restart
                            </Link>
                            .
                        </>
                    )}
                    <Waiting updates={updates} serverId={server.id} />
                </>
            );
            actions = restart.server && !restart.byItself && (
                <Button href={tabHref(server.id, 'updates')} variant="default">
                    See updates
                </Button>
            );
    }

    return (
        <AnswerCard
            answer={answer}
            page={page}
            detail={detail}
            actions={actions}
            failed={starting.failed}
            restart={trouble && trouble !== 'silent' && restart.server && restartLine('It also needs a')}
        />
    );
}

function AnswerCard({
    answer,
    page,
    detail,
    actions,
    failed,
    restart,
}: {
    answer: ServerAnswer;
    page: ServerShowPageProps;
    detail: ReactNode;
    actions: ReactNode;
    failed: ReturnType<typeof useStartDatabase>['failed'];
    restart: ReactNode;
}) {
    const { server, outage, stopped = [] } = page;
    const { trouble } = answer;
    const guide = trouble && guideFor[trouble];
    return (
        <Card
            as="section"
            aria-labelledby="answer-title"
            tone={answer.look.tone === 'bad' ? 'danger' : answer.look.tone === 'warn' ? 'attention' : 'default'}
            className="flex flex-wrap items-center gap-x-6 gap-y-3 p-4"
        >
            <div className="min-w-0 flex-[1_1_20rem]">
                <h2
                    id="answer-title"
                    className="flex items-start gap-2.5 text-answer text-balance text-fg [overflow-wrap:anywhere]"
                >
                    <StatusMark tone={answer.look.tone} size={14} className="mt-[3px]" />
                    <span className="min-w-0">{answer.sentence}</span>
                </h2>
                <p className="mt-1 max-w-[80ch] pl-6 text-ui leading-relaxed text-pretty text-fg-muted empty:hidden [overflow-wrap:anywhere]">
                    {outage?.answers_since && !outage.unchecked && (
                        <span className="mb-1 block text-fg-2">
                            {outage.kind === 'database' ? outage.name : 'The server'} answers again. Making sure that it
                            stays. <WentDown outage={outage} /> <Who outage={outage} />
                        </span>
                    )}
                    {detail}
                    <MissedChecks page={page} named={Boolean(trouble)} />
                    {restart && <span className="mt-1 block">{restart}</span>}
                </p>
                {guide && <GuideLink to={guide} className="mt-1.5 ml-6" />}
            </div>
            {actions && (
                <ActionBar className={cn('sm:w-auto', stopped.length > 1 && 'flex-wrap!')}>{actions}</ActionBar>
            )}
            {trouble === 'database' && failed && (
                <div className="min-w-0 basis-full sm:pl-6">
                    <StartFailed server={server.id} failed={failed} />
                </div>
            )}
        </Card>
    );
}

function MissedChecks({ page, named }: { page: ServerShowPageProps; named: boolean }) {
    const missed = page.unchecked_databases ?? [];
    if (!missed.length) return null;
    return (
        <span className={cn('block text-fg-2', named && 'mt-1')}>
            {missed.map(({ kind, reason, advice }) => (
                <span className="block" key={kind}>
                    {named && `${checkTitle([kind], page.server.name)}. `}
                    {!named && missed.length > 1 && `${partName(kind)}. `}
                    {reason} {advice}
                </span>
            ))}
            Sokmo keeps checking every minute.
        </span>
    );
}
