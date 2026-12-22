import { Link } from '@inertiajs/react';
import { Fragment, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { Reaction, Who } from '@/components/notifications/Outages';
import { waitingName } from '@/components/ServerUpdates';
import { Time } from '@/components/Time';
import { usePermissions } from '@/hooks/usePermissions';
import { cn } from '@/lib/cn';
import { formatBytes, formatLatency, formatList, formatNumber, formatPercent, plural, pluralWord } from '@/lib/format';
import type { ServerAnswer } from '@/lib/serverState';
import { tidyNote } from '@/lib/status';
import type { SiteUnit } from '@/types/models';
import type { ServerShowPageProps } from '@/types/pages';

import type { FixKind } from './FixDialog';
import { tabHref } from '@/lib/serverParts';

const NAMED = 3;
const link = 'tap-compact text-accent-fg hover:underline [overflow-wrap:anywhere]';

function Names({ sites, detail }: { sites: SiteUnit[]; detail?: (site: SiteUnit) => string | undefined }) {
    const rest = sites.length - NAMED;
    return (
        <>
            {sites.slice(0, NAMED).map((site, i) => (
                <Fragment key={site.id}>
                    {i > 0 && ', '}
                    <Link href={`/sites/${site.id}`} className={link}>
                        {site.name}
                    </Link>
                    {detail?.(site) && ` ${detail(site)}`}
                </Fragment>
            ))}
            {rest > 0 && ` and ${formatNumber(rest)} more`}
        </>
    );
}

/** What waits, in the words of the updates tab. Ordinary packages are left to a person and are no news. */
function Waiting({ updates, serverId }: Pick<ServerShowPageProps, 'updates'> & { serverId: string }) {
    const fixes = updates?.waiting.filter((update) => update.kind !== 'other') ?? [];
    if (fixes.length === 0) return null;
    const names = fixes.slice(0, NAMED).map(waitingName);
    if (fixes.length > NAMED) names.push(`${formatNumber(fixes.length - NAMED)} more`);
    const one = fixes.length === 1 && fixes[0].packages === 1;
    return (
        <>
            {' '}
            <Link href={tabHref(serverId, 'updates')} className={link}>
                {formatList(names)}
            </Link>{' '}
            {one ? 'waits' : 'wait'}. The server installs {one ? 'it' : 'them'} by itself, within about a day.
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
    const { server, sites, metrics, disk, updates, outage, metric_limits: limits, can_manage: manage } = page;
    const { deploy: canReact } = usePermissions();
    const { trouble, sites: about } = answer;
    const latest = metrics?.latest;
    const down = sites.filter((site) => site.status === 'down').length;
    const waiting = sites.filter((site) => site.status === 'waiting').length;
    const needsRestart = latest?.reboot_required === true;
    const openSites =
        about.length === 1 ? (
            <Button href={`/sites/${about[0].id}`} variant="primary">
                Open the site
            </Button>
        ) : (
            <Button href={tabHref(server.id, 'sites')} variant="primary">
                See the sites
            </Button>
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
                        (down > 0
                            ? `${formatNumber(down)} of its ${plural(sites.length, 'site')} ${pluralWord(down, 'is', 'are')} down. `
                            : `${sites.length === 1 ? 'Its site is' : 'None of its sites is'} ${sites.length === 1 ? 'not ' : ''}down. `)}
                    {outage && <Who outage={outage} />}
                </>
            );
            actions = (manage || (outage && canReact)) && (
                <>
                    {manage && (
                        <Button href={`${tabHref(server.id, 'settings')}#remove-server`} variant="default">
                            Remove server…
                        </Button>
                    )}
                    {outage && canReact && <Reaction outage={outage} />}
                </>
            );
            break;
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
                    See what fills it…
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
                    Change the limit…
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
                        detail={(site) =>
                            trouble !== 'failed' && !site.deploy_failed && typeof site.response_ms === 'number'
                                ? `answers in ${formatLatency(site.response_ms)}`
                                : undefined
                        }
                    />
                );
            actions = openSites;
            break;
        default:
            detail = (
                <>
                    {waiting > 0 &&
                        `${plural(waiting, 'site')} ${pluralWord(waiting, 'waits for its', 'wait for their')} first deploy. `}
                    {needsRestart && 'It needs a restart to use its last updates.'}
                    <Waiting updates={updates} serverId={server.id} />
                </>
            );
            actions = needsRestart && (
                <Button href={tabHref(server.id, 'updates')} variant="default">
                    See updates
                </Button>
            );
    }

    return (
        <Card
            as="section"
            aria-labelledby="answer-title"
            className={cn(
                'flex flex-wrap items-center gap-x-6 gap-y-3 px-4 py-4 sm:px-5',
                answer.look.tone === 'bad' && 'border-danger-line',
            )}
        >
            <div className="min-w-0 flex-[1_1_20rem]">
                <h2
                    id="answer-title"
                    className="text-[17px] leading-6 font-semibold tracking-[-0.01em] text-balance text-fg [overflow-wrap:anywhere]"
                >
                    {answer.sentence}
                </h2>
                <p className="mt-1 max-w-[80ch] text-ui leading-relaxed text-pretty text-fg-muted empty:hidden [overflow-wrap:anywhere]">
                    {detail}
                </p>
            </div>
            {actions && <ActionBar className="sm:w-auto">{actions}</ActionBar>}
        </Card>
    );
}
