import { router } from '@inertiajs/react';
import { useEffect, useRef } from 'react';

import { passwordMoves } from '@/components/database/NewPassword';
import { phpWorks } from '@/components/SitePhp';
import { useLivePoll } from '@/hooks/useLivePoll';
import { useOnDemand } from '@/hooks/useOnDemand';
import { isOpen } from '@/lib/redis';
import { changesWhileWorking, deployProps, siteTabFollows } from '@/lib/siteParts';
import type { Readiness } from '@/lib/siteReadiness';
import type { BuildState, DeploymentStatus } from '@/types/models';
import type { SiteShowPageProps } from '@/types/pages';

const buildMoves = (build: SiteShowPageProps['build']) =>
    build?.last[0]?.state === 'running' || build?.last[0]?.state === 'waiting';

interface DeployNews {
    id: string | null;
    status: DeploymentStatus | null;
    release_id: number | null;
    failure: string | null;
    build: string | null;
    state: BuildState | null;
    push: string | null;
}

function deployChanged(page: SiteShowPageProps, news: DeployNews) {
    const latest = page.deployments[0];
    if (news.id !== (latest?.id ?? null) || news.status !== (latest?.status ?? null)) return true;
    return (
        news.release_id !== (page.site.release_id ?? null) || news.failure !== (page.failed_build?.failed_at ?? null)
    );
}

function buildChanged(page: SiteShowPageProps, news: DeployNews) {
    if (page.tab !== 'build') return false;
    const last = page.build?.last[0];
    return (
        news.build !== (last?.deployment_id ?? null) ||
        news.state !== (last?.state ?? null) ||
        news.push !== (page.build?.waiting_push?.sha ?? null)
    );
}

/** Whether something changes the site now, so the page asks every few seconds. */
function isWorking(page: SiteShowPageProps, state: Readiness) {
    const { site, domains, php, database_login_change, redis_change } = page;
    const movingDomain = domains?.change?.state === 'queued' || domains?.change?.state === 'running';
    return (
        Boolean(site.removing) ||
        state.deploying ||
        state.setupBusy ||
        Boolean(site.setup_waiting) ||
        state.environmentPending ||
        movingDomain ||
        phpWorks(php) ||
        passwordMoves(database_login_change) ||
        (isOpen(redis_change) && redis_change?.step !== 'setup')
    );
}

/** Keeps the page of a site up to date. `range` is what the chart of the answer times shows. */
export function useSitePolls(page: SiteShowPageProps, state: Readiness, setupAsked: boolean, range?: string): void {
    const { tab, site, build, what_changed, where_it_stops } = page;
    const { environmentPending } = state;
    const working = setupAsked || isWorking(page, state);
    useLivePoll(working, 3000, changesWhileWorking, 'pause');
    // The last build on its page says how it goes.
    const building = tab === 'build' && buildMoves(build);
    useLivePoll(tab === 'build' && (working || building), 3000, ['build'], 'pause');
    const quiet = (one: typeof tab) => !working && tab === one;
    const follows = quiet('overview') || quiet('deployments') || (quiet('build') && !building);
    useLivePoll<DeployNews>(
        follows,
        15_000,
        {
            prop: 'deploy_news',
            changed: (news) => deployChanged(page, news) || buildChanged(page, news),
            reload: ['site', ...deployProps, 'fleet', ...(tab === 'build' ? ['build'] : [])],
        },
        'pause',
    );
    // What changes without a deploy, each tab with a clock of its own: the health, a setup, a removal.
    useLivePoll(quiet('overview'), 60_000, [...siteTabFollows('overview'), ...(range ? [range] : [])], 'pause');
    useLivePoll(quiet('deployments'), 60_000, siteTabFollows('deployments'), 'pause');
    useLivePoll(quiet('protection'), 60_000, siteTabFollows('protection'), 'pause');
    useLivePoll(quiet('redis'), 60_000, siteTabFollows('redis'), 'pause');

    // Its server answers in its own time, and also when somebody comes from another tab.
    const asksServer = tab === 'overview' && Boolean(what_changed);
    useOnDemand(asksServer ? 'where_it_stops' : undefined, !asksServer || where_it_stops !== undefined);

    // Another live release has other values for the browser in it, and somebody else can have saved a key while a
    // change of the environment went to the server. The poll says so, and only then the page asks for them.
    const buildWas = useRef({ release: site.release_id, pending: environmentPending });
    useEffect(() => {
        const was = buildWas.current;
        buildWas.current = { release: site.release_id, pending: environmentPending };
        const arrived = was.pending && !environmentPending;
        if ((was.release !== site.release_id || arrived) && tab === 'environment')
            router.reload({ only: ['env_next_build'] });
    }, [site.release_id, environmentPending, tab]);
}
