import { router, usePage } from '@inertiajs/react';
import { useEffect, useRef, useState, type ComponentProps } from 'react';

import { useAnswerRange } from '@/components/AnswerTimes';
import { AppNews, RanOut } from '@/components/AppNews';
import { previewDeploy } from '@/components/deploy/DeployDialog';
import { RollbackDialog } from '@/components/deploy/RollbackDialog';
import { FirstDeploy } from '@/components/FirstDeploy';
import { Banner, FormAlert } from '@/components/FormAlert';
import { Reaction, WentDown, Who } from '@/components/notifications/Outages';
import { PageHeader } from '@/components/PageHeader';
import { UnknownProgram } from '@/components/server/ServerPrograms';
import { useSiteRestart } from '@/components/site/restart';
import { RestartDialog } from '@/components/site/RestartDialog';
import { SetupBanner } from '@/components/site/SetupBanner';
import { RemovalFailed, RepositoryLost, SiteUnknown } from '@/components/site/SiteBanners';
import { SiteHeader, type ReleaseActions } from '@/components/site/SiteHeader';
import { SiteTabPanel } from '@/components/site/SiteTabPanel';
import { useSitePolls } from '@/components/site/useSitePolls';
import { useSiteRollback } from '@/components/site/useSiteRollback';
import { useSiteSetup } from '@/components/site/useSiteSetup';
import { useAskedInAddress, useSiteShortcuts } from '@/components/site/useSiteShortcuts';
import { SiteStoryBanner } from '@/components/SiteStoryBanner';
import { useUrlState } from '@/hooks/useUrlState';
import { announce } from '@/lib/announce';
import { asksToSetUp } from '@/lib/arrival';
import { siteTabHref, siteTabVisit } from '@/lib/siteParts';
import { siteReadiness } from '@/lib/siteReadiness';
import { siteStory } from '@/lib/siteStory';
import { lookFor, siteStatus, wentLive } from '@/lib/status';
import { OverviewPanel } from '@/pages/Sites/Overview';
import type { SiteDetail } from '@/types/models';
import type { SiteShowPageProps, SiteTab } from '@/types/pages';

function storyHashes({ deployments, failed_build }: SiteShowPageProps) {
    return [deployments[0]?.sha, failed_build?.full_sha ?? failed_build?.sha];
}

/** Errors the deploy and rollback actions can come back with. */
const actionErrorKeys = ['deploy', 'sha', 'release_id'] as const;

function useSpokenStatus(site: SiteDetail) {
    const last = useRef(site.status);
    useEffect(() => {
        if (last.current === site.status) return;
        last.current = site.status;
        announce(`${site.name} is now ${lookFor(siteStatus, site.status).label.toLowerCase()}.`);
    }, [site.status]);
}

function Removing({ site }: { site: SiteDetail }) {
    return (
        <>
            <PageHeader crumbs={[{ label: 'Sites', href: '/sites' }, { label: site.name }]} title={site.name} />
            <Banner tone="info">
                <span role="status">Removing… This may take several minutes.</span>
            </Banner>
        </>
    );
}

/** What leads on the overview. A site that never had a deploy and is half removed has neither. */
function Overview({ page, ...props }: ComponentProps<typeof OverviewPanel> & { page: SiteShowPageProps }) {
    const { state, canManage, canDeploy, onOpenTab } = props;
    const { site } = page;
    if (!state.beforeFirst) return <OverviewPanel page={page} {...props} />;
    if (state.removing) return null;
    return (
        <FirstDeploy
            site={state.needsSetup ? { ...site, setup_status: 'failed' } : site}
            keys={(page.env_keys ?? []).map(({ key }) => key)}
            before={page.first_deploy}
            canManage={canManage}
            canDeploy={canDeploy}
            onEnvironment={() => onOpenTab('environment')}
            onDeploy={() => previewDeploy(site.id)}
        />
    );
}

/** The frame of a site: its header, what is wrong with it, its dialogs, and the tab that is open. */
export default function SitePage(page: SiteShowPageProps) {
    const { site } = page;
    if (site.runtime !== 'unknown') return <SitesShow {...page} />;
    return (
        <>
            <PageHeader
                crumbs={[{ label: 'Sites', href: '/sites' }, { label: site.name }]}
                title={site.name}
                description={site.domain}
            />
            <SiteUnknown language />
        </>
    );
}

function SitesShow(page: SiteShowPageProps) {
    const { tab, site, deployments, rollback_target, outage, database_choice } = page;
    const canManage = page.can_manage === true;
    const pageErrors = usePage().props.errors as Record<string, string | undefined> | undefined;
    const state = siteReadiness(page);
    const setupNews = page.setup_database?.state === 'unknown' ? null : state.setupNews;
    const canDeploy = page.can_deploy === true && !state.removing;
    const { deploying, environmentPending, setupBusy, setUp } = state;
    /** A form on the page has changes that are not saved. */
    const [dirty, setDirty] = useState(false);
    const [logSource, setLogSource] = useUrlState('source', 'web');
    const setup = useSiteSetup(site.id, tab, state);
    const restart = useSiteRestart(site.id);
    const rollback = useSiteRollback(site.id);
    const answerView = useAnswerRange(page.answers_day);
    useSitePolls(page, state, setup.asked, answerView.prop);
    useSpokenStatus(site);

    const latest = deployments[0];
    const liveDeploy = deployments.find((d) => wentLive(d) && d.release_id === site.release_id);
    const openTab = (to: SiteTab, query = '') => router.visit(siteTabHref(site.id, to) + query, siteTabVisit(to));
    const askRollback = () => rollback.ask(rollback_target);
    const canRestart = canDeploy && state.setup === 'ok' && !environmentPending;
    const free = !rollback.busy && !environmentPending;
    const actions: ReleaseActions = {
        deploying,
        mayDeploy: free && !setupBusy && setUp,
        mayRollBack: free && !deploying && Boolean(rollback_target),
        hasRollback: Boolean(rollback_target),
        onDeploy: () => previewDeploy(site.id),
        onRollback: askRollback,
    };
    useSiteShortcuts({
        siteId: site.id,
        latest,
        mayDeploy: canDeploy && actions.mayDeploy && !deploying && !dirty,
        mayRollBack: canDeploy && actions.mayRollBack && !dirty,
        onRollback: askRollback,
        onEnvironment: () => openTab('environment'),
    });
    useAskedInAddress(
        latest,
        () => {
            if (!canDeploy || deploying) return;
            if (!rollback_target) rollback.refuse();
            askRollback();
        },
        (target) => canRestart && restart.ask(target),
    );

    if (site.removing) return <Removing site={site} />;

    const story = siteStory({
        site,
        latest,
        steps: page.latest_steps,
        daemons: page.daemons,
        failedBuild: page.failed_build,
        rollbackSha: rollback_target?.sha,
        canDeploy: canDeploy && !environmentPending,
        canRestart,
        toldDown: Boolean(outage) && !outage?.answers_since,
        answersAgain: Boolean(outage?.answers_since) && !outage?.unchecked,
        changed: page.what_changed,
        reason: page.where_it_stops?.reason,
        databaseStopped: page.database_stopped,
    });
    // One white button on a screen: a card has the next step.
    const cardLeads =
        tab === 'protection' ||
        tab === 'backups' ||
        tab === 'redis' ||
        (tab === 'settings' && canManage && page.arrival !== undefined && asksToSetUp(page.arrival));
    const overview = tab === 'overview';

    return (
        <>
            <SiteHeader
                {...page}
                state={state}
                actions={actions}
                leads={!cardLeads && !(overview && story?.step)}
                dirty={dirty}
                canDeploy={canDeploy}
            />

            {story && (
                <SiteStoryBanner
                    story={story}
                    site={site}
                    hashes={storyHashes(page)}
                    thin={!overview}
                    // #224, part 2: `said` takes the last line of the app's own log here, once the deploy engine keeps it.
                    onRollback={askRollback}
                    onRestart={(target) =>
                        // Its result, and any error, show under Processes.
                        overview
                            ? restart.ask(target)
                            : router.visit(`${siteTabHref(site.id, 'overview')}?confirm=restart-${target}`)
                    }
                    onAppLog={() => (tab === 'logs' ? setLogSource('web') : openTab('logs'))}
                    onRedeploy={() => previewDeploy(site.id, undefined, latest?.release_id ?? undefined)}
                    meta={
                        outage && (
                            <>
                                <WentDown outage={outage} /> <Who outage={outage} />
                            </>
                        )
                    }
                >
                    {outage && page.can_deploy && <Reaction outage={outage} quiet />}
                </SiteStoryBanner>
            )}

            {site.removal_error && (
                <RemovalFailed page={page} setup={setup} needsSetup={state.needsSetup} canManage={canManage} />
            )}
            {site.repository_lost && <RepositoryLost site={site} canManage={canManage} />}
            {overview && page.php_limit && <RanOut siteId={site.id} limit={page.php_limit} />}
            {overview && page.app_news && (
                <AppNews siteId={site.id} repo={site.repository} news={page.app_news} canManage={canManage} />
            )}
            {page.can_deploy !== true && (
                <Banner tone="info">
                    You can look around, but your role can’t deploy, roll back or restart this site. Ask an owner or
                    admin for deploy rights.
                </Banner>
            )}
            <FormAlert
                title="Couldn’t do that"
                messages={actionErrorKeys.map((key) => rollback.errors[key] ?? pageErrors?.[key])}
            />
            {state.setup === 'unknown' && <SiteUnknown />}
            <UnknownProgram program={page.setup_database} />
            {setupNews && (
                <SetupBanner
                    stage={page.setup_stage}
                    php={site.php_version}
                    output={page.setup_php ?? []}
                    installation={page.setup_database}
                    hasDatabase={database_choice === 'local' || database_choice === 'server'}
                    status={setupNews}
                    error={site.setup_error}
                    errorCode={site.setup_error_code}
                    serverName={site.server_name}
                    serverId={site.server_id}
                    serverStatus={site.server_status}
                    update={Boolean(site.release_id)}
                    busy={setup.starting}
                    actionError={setup.error ?? pageErrors?.setup ?? pageErrors?.operation}
                    onRetry={setup.run}
                    databaseHost={page.database_host}
                    canManage={canManage}
                />
            )}

            <div className="flex min-w-0 flex-col gap-3.5">
                {!overview ? (
                    <SiteTabPanel
                        page={page}
                        state={state}
                        canManage={canManage}
                        canDeploy={canDeploy}
                        onDirty={setDirty}
                        rollingBack={rollback.busy}
                        logSource={logSource}
                        onLogSource={setLogSource}
                        restart={restart}
                        canRestart={canRestart}
                        errors={pageErrors}
                    />
                ) : (
                    <Overview
                        page={page}
                        state={state}
                        setup={setup}
                        restart={restart}
                        answerView={answerView}
                        errors={pageErrors}
                        canManage={canManage}
                        canDeploy={canDeploy}
                        onOpenTab={openTab}
                    />
                )}
            </div>

            <RestartDialog domain={site.domain} restart={restart} />
            <RollbackDialog
                site={site}
                target={rollback.target}
                live={liveDeploy}
                busy={rollback.busy}
                close={() => rollback.ask(null)}
                restore={rollback.run}
            />
        </>
    );
}
