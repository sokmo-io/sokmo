import { useMemo, useState } from 'react';

import { Button } from '@/components/Button';
import { FirstRunChecklist, SitesEmpty, useFirstRun } from '@/components/FirstRun';
import { Plus } from '@/components/icons';
import { LOOK_LINES, LookCard } from '@/components/overview/LookCard';
import { FewServers, ServerMap } from '@/components/overview/ServersCard';
import { ServerUsageCard } from '@/components/overview/ServerUsage';
import { SitesCard } from '@/components/overview/SitesCard';
import { StateCard } from '@/components/overview/StateCard';
import { AnswerTimeCard, DeploysCard, LatestCard } from '@/components/overview/Trends';
import { PageHeader } from '@/components/PageHeader';
import { PanelReleaseNotice } from '@/components/PanelUpdate';
import { ProjectFilter } from '@/components/ProjectFilter';
import { Time } from '@/components/Time';
import { useListNav } from '@/hooks/useHotkeys';
import { useInProject } from '@/hooks/useInProject';
import { useLivePoll } from '@/hooks/useLivePoll';
import { usePermissions } from '@/hooks/usePermissions';
import { cn } from '@/lib/cn';
import { plural } from '@/lib/format';
import { overviewLayout, overviewLine, totalOf } from '@/lib/overview';
import type { OverviewPageProps } from '@/types/pages';

const liveProps = [
    'project',
    'summary',
    'went_back',
    'troubles',
    'troubles_total',
    'map',
    'sites',
    'servers',
    'usage',
    'answer_times',
    'diary',
    'deploys_per_day',
    'fleet',
    'first_run',
];

export default function Overview({
    project,
    summary,
    went_back,
    troubles,
    troubles_total,
    map,
    sites,
    servers,
    usage,
    answer_times,
    diary,
    deploys_per_day,
}: OverviewPageProps) {
    const inProject = useInProject();
    const { manage } = usePermissions();
    const run = useFirstRun();
    const checklist = run && !run.hidden ? run : null;
    const moving = !!checklist?.steps.some((step) => step.state === 'running' || step.started);
    useLivePoll(moving, 4000, liveProps);
    useLivePoll(!moving && (!!checklist || summary.servers.total > summary.servers.waiting), 15000, liveProps);

    const total = totalOf(summary.sites);
    // The backend sends an age, so a wrong clock on this computer can't bend it.
    const checkedAt = useMemo(
        () =>
            typeof summary.last_check_seconds === 'number'
                ? // oxlint-disable-next-line react/purity -- the moment that this summary came, kept until the next one
                  new Date(Date.now() - summary.last_check_seconds * 1000).toISOString()
                : null,
        [summary],
    );

    const [whole, setWhole] = useState(false);
    // The checklist names one server and one site, and says itself when their setup failed.
    const failed = checklist?.steps.filter((step) => step.state === 'failed').map((step) => step.id) ?? [];
    const shown = troubles.filter(
        (trouble) =>
            !(trouble.kind === 'setup_failed' && failed.includes(trouble.server_id)) &&
            !(trouble.kind === 'site' && trouble.problem === 'setup_failed' && failed.includes(trouble.id)),
    );
    const lines = shown.map((trouble) => overviewLine(trouble, inProject));
    const looks = whole ? lines : lines.slice(0, LOOK_LINES);
    const live = total > 0 && !checklist;
    const listed = live ? sites : [];
    const hosts = checklist ? [] : map.servers;
    const nav = useListNav([
        ...looks.map((line) => line.href),
        ...listed.map((site) => `/sites/${site.id}`),
        ...hosts.map((server) => `/servers/${server.id}`),
    ]);
    const rowsFrom =
        (start: number): typeof nav.rowProps =>
        (index) =>
            nav.rowProps(start + index);
    const hostRows = rowsFrom(looks.length + listed.length);
    const beside = lines.length > 0 || listed.length > 0;
    const { columns, charts, roomy } = overviewLayout({
        lines: looks.length,
        sites: listed.length,
        servers: hosts.length,
        measured: servers.length > 0,
        rest: map.rest !== null,
    });
    const trends = live
        ? [
              <AnswerTimeCard key="answer" times={answer_times} sites={total} />,
              <DeploysCard key="deploys" days={deploys_per_day} />,
              ...(usage.length > 0 ? [<ServerUsageCard key="usage" servers={usage} />] : []),
          ]
        : [];
    const below = trends.slice(charts);
    const look = (
        <LookCard
            lines={lines}
            total={troubles_total - (troubles.length - shown.length)}
            whole={whole}
            onShowAll={() => setWhole(true)}
            rowProps={rowsFrom(0)}
        />
    );

    return (
        <>
            <PageHeader
                // Not a plain text, so that it stays on a phone, where the header has only the logo.
                title={<>Overview</>}
                description={
                    summary.servers.total > 0 && (
                        <>
                            {plural(total, 'site')} on {plural(summary.servers.total, 'server')}
                            {total > 0 && (
                                <>
                                    {' '}
                                    · <Time at={checkedAt} prefix="checked " fallback="not checked yet" />
                                </>
                            )}
                        </>
                    )
                }
                actionsClassName="max-sm:[&>*]:flex-1!"
                actions={
                    <>
                        <ProjectFilter project={project} className="self-auto" />
                        {!checklist && total > 0 && manage && (
                            <Button href={inProject('/sites/create')} icon={Plus}>
                                Create a site
                            </Button>
                        )}
                    </>
                }
            />

            <PanelReleaseNotice />

            {checklist && lines.length > 0 && look}
            {checklist && <FirstRunChecklist run={checklist} />}
            {live && <StateCard summary={summary} troubles={troubles} sites={sites} went_back={went_back} />}
            {!checklist && total === 0 && <SitesEmpty project={project} />}

            {!checklist && (lines.length > 0 || live) && (
                <div className={cn('grid grid-cols-1 gap-3.5', columns && 'xl:grid-cols-[minmax(0,1fr)_404px]')}>
                    {beside && (
                        <div className="flex min-w-0 flex-col gap-3.5 *:last:flex-1">
                            {lines.length > 0 && look}
                            {listed.length > 0 && (
                                <SitesCard sites={listed} total={total} rowProps={rowsFrom(looks.length)} />
                            )}
                        </div>
                    )}
                    {hosts.length > 0 && (
                        <div
                            className={cn(
                                'grid min-w-0 gap-3.5 xl:flex xl:flex-col xl:*:not-first:flex-1',
                                charts === 0 && 'xl:*:flex-1',
                                charts === 2 && 'md:max-xl:grid-cols-2 md:max-xl:*:first:col-span-2',
                            )}
                        >
                            {servers.length > 0 ? (
                                <FewServers
                                    servers={servers}
                                    map={map}
                                    marks={listed.length === 0}
                                    wide={!columns}
                                    roomy={roomy}
                                    rowProps={hostRows}
                                />
                            ) : (
                                <ServerMap
                                    map={map}
                                    total={summary.servers.total}
                                    wide={!columns}
                                    rowProps={hostRows}
                                />
                            )}
                            {trends.slice(0, charts)}
                        </div>
                    )}
                </div>
            )}

            {live && (
                <div
                    className={cn(
                        'grid grid-cols-1 gap-3.5',
                        below.length > 0 && 'md:grid-cols-2',
                        below.length > 1 && 'xl:grid-cols-3',
                    )}
                >
                    {below}
                    <LatestCard
                        entries={diary}
                        className={
                            below.length > 2 ? 'xl:col-span-3' : below.length > 1 ? 'md:max-xl:col-span-2' : undefined
                        }
                    />
                </div>
            )}
        </>
    );
}
