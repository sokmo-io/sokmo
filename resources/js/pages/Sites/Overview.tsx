import { AnswerTimes, type useAnswerRange } from '@/components/AnswerTimes';
import { HealthStrip, SiteKpis } from '@/components/site/Health';
import { LastDeploy } from '@/components/site/LastDeploy';
import { Processes } from '@/components/site/Processes';
import { Releases } from '@/components/site/Releases';
import type { SiteRestart } from '@/components/site/restart';
import { UptimeCard } from '@/components/site/UptimeCard';
import type { SiteSetup } from '@/components/site/useSiteSetup';
import { WhatChangedCard } from '@/components/WhatChangedCard';
import { WhatTheAppSays } from '@/components/WhatTheAppSays';
import { WhereItStopsCard } from '@/components/WhereItStopsCard';
import { useRoomy, useTwoColumns } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { markDeploys } from '@/lib/health';
import { USUAL_QUEUE } from '@/lib/queue';
import type { Readiness } from '@/lib/siteReadiness';
import type { DeploymentRow } from '@/types/models';
import type { SiteShowPageProps, SiteTab } from '@/types/pages';

type Page = Pick<
    SiteShowPageProps,
    | 'site'
    | 'deployments'
    | 'releases_kept'
    | 'latest_steps'
    | 'daemons'
    | 'queue'
    | 'pulse'
    | 'uptime_days'
    | 'status_page'
    | 'incident_page'
    | 'outage'
    | 'answers_day'
    | 'answers_week'
    | 'answers_month'
    | 'what_changed'
    | 'where_it_stops'
    | 'database_choice'
>;

/** How the site is, what went live last and what runs. When it is down, first where it stops. */
export function OverviewPanel({
    page,
    state,
    setup,
    restart,
    liveDeploy,
    answerView,
    errors,
    canManage,
    canDeploy,
    onOpenTab,
}: {
    page: Page;
    state: Readiness;
    setup: SiteSetup;
    restart: SiteRestart;
    liveDeploy?: DeploymentRow;
    answerView: ReturnType<typeof useAnswerRange>;
    errors?: Record<string, string | undefined>;
    canManage: boolean;
    canDeploy: boolean;
    onOpenTab: (tab: SiteTab, query?: string) => void;
}) {
    const { site, deployments, latest_steps, queue = USUAL_QUEUE, pulse, uptime_days, database_choice } = page;
    const { answers_day, answers_week, answers_month, what_changed, where_it_stops } = page;
    const roomy = useRoomy();
    const twoColumns = useTwoColumns();
    const latest = deployments[0];
    const checks = markDeploys(pulse, deployments);
    const appSays = what_changed && where_it_stops !== null && (
        <WhatTheAppSays stops={where_it_stops} onOpenLog={() => onOpenTab('logs')} />
    );
    const uptime = uptime_days.length > 0 && <UptimeCard {...page} canManage={canManage} />;
    return (
        <>
            {!what_changed && (
                <>
                    <div className="grid grid-cols-1 items-stretch gap-3.5 lg:grid-cols-[minmax(0,1fr)_auto]">
                        <HealthStrip pulse={checks} path={site.health_path ?? '/up'} tall={uptime_days.length > 0} />
                        {uptime}
                    </div>
                    <SiteKpis
                        pulse={pulse}
                        latest={latest}
                        liveDeploy={liveDeploy}
                        sha={site.release_sha}
                        unknown={site.release_unknown}
                    />
                </>
            )}

            {what_changed && where_it_stops !== null && (
                <WhereItStopsCard
                    stops={where_it_stops}
                    site={site}
                    hasDatabase={database_choice === 'local' || database_choice === 'server'}
                    checkedAt={pulse.at(-1)?.checked_at}
                />
            )}

            <div className="grid grid-cols-1 items-start gap-3.5 xl:grid-cols-[minmax(0,1fr)_400px]">
                <div className="flex min-w-0 flex-col gap-3.5">
                    {what_changed && (
                        <WhatChangedCard changed={what_changed} siteId={site.id} pulse={pulse} day={answers_day} />
                    )}
                    {!twoColumns && appSays}
                    {latest_steps.length > 0 && latest && <LastDeploy deployment={latest} steps={latest_steps} />}
                    <Releases {...page} state={state} canDeploy={canDeploy} shown={roomy ? 5 : 3} />
                </div>

                <div
                    className={cn(
                        'grid min-w-0 grid-cols-1 gap-3.5',
                        // Too narrow for a column of their own: the two small cards stand side by side.
                        what_changed &&
                            uptime &&
                            'md:max-xl:grid-cols-[auto_minmax(0,1fr)] md:max-xl:[&>:nth-child(n+3)]:col-span-full',
                    )}
                >
                    {twoColumns && appSays}
                    {what_changed && uptime}
                    <Processes
                        {...page}
                        queue={queue}
                        state={state}
                        setup={setup}
                        restart={restart}
                        canManage={canManage}
                        canDeploy={canDeploy}
                        errors={errors}
                        onOpenLog={() => onOpenTab('logs', '?source=scheduler')}
                    />
                    {checks.length > 0 && (
                        <AnswerTimes
                            path={site.health_path ?? '/up'}
                            pulse={pulse}
                            deployments={deployments}
                            day={answers_day}
                            week={answers_week}
                            month={answers_month}
                            view={answerView}
                        />
                    )}
                </div>
            </div>
        </>
    );
}
