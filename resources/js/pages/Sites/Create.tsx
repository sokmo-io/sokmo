import { useId, type ComponentProps } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { NewSiteBuild } from '@/components/build/NewSiteBuild';
import { Button } from '@/components/Button';
import { Banner } from '@/components/FormAlert';
import { ChooseRepository, NoGitHub, NoServer } from '@/components/new-site/BeforeTheForm';
import { DatabaseFields } from '@/components/new-site/DatabaseFields';
import { DetailsCard } from '@/components/new-site/DetailsCard';
import { FoundCard } from '@/components/new-site/FoundCard';
import { NewSiteAside } from '@/components/new-site/NewSiteAside';
import { RedisFields } from '@/components/new-site/RedisFields';
import { useNewSite, type NewSite } from '@/components/new-site/useNewSite';
import { FirstSiteWay, PreparingServer, WhereSitesRun } from '@/components/LocalServer';
import { useLivePoll } from '@/hooks/useLivePoll';
import { isReady } from '@/lib/newSite';
import { PageHeader } from '@/components/PageHeader';
import type { SiteCreatePageProps } from '@/types/pages';

/** What is missing before the site can be made. Nothing while an answer is on its way. */
function notYet({ start, reading: { branches, hasBranch } }: NewSite): string | null {
    if (branches.error) return 'Sokmo could not load the branches from GitHub. Use “Try again” under Branch.';
    if (branches.data && !branches.data.branches.length)
        return 'This repository has no branch yet. Push your first commit.';
    if (branches.data && !hasBranch) return 'Choose a branch first.';
    if (start.ready.length) return null;
    return start.noAnswer ? 'No server can take this site now.' : 'None of your servers is ready yet.';
}

function NewSiteForm({ site, page }: { site: NewSite; page: SiteCreatePageProps }) {
    const { form, stopped, builds_on, server, start, reading } = site;
    const { source } = reading;
    const missing = notYet(site);
    const missingId = useId();
    return (
        // Below its second column the cards of the side stand beside each other under the database, and the buttons
        // come last.
        <form
            ref={site.formRef}
            onSubmit={site.submit}
            noValidate
            className="grid min-w-0 grid-cols-1 gap-3.5 *:min-w-0 sm:grid-cols-2 xl:grid-cols-[minmax(0,1fr)_340px] xl:grid-rows-[auto_1fr] xl:items-start"
        >
            <div className="contents flex-col gap-3.5 *:min-w-0 max-xl:*:col-span-full xl:flex">
                <FoundCard site={site} />
                {!stopped && (
                    <DetailsCard
                        site={site}
                        servers={page.servers}
                        hidesDatabaseServers={Boolean(page.has_database_servers)}
                    />
                )}
                {!stopped && builds_on && server && (
                    <NewSiteBuild
                        className="max-xl:order-2"
                        value={builds_on}
                        onChange={(place) => site.set('builds_on', place)}
                        suggested={site.suggestedBuild}
                        refusal={site.refusal}
                        warning={site.buildWarning}
                        frontend={source.data?.server_build?.frontend}
                        hasFile={source.data?.workflow === true}
                        buildsBranch={source.data?.builds_branch}
                        branch={form.data.branch}
                        server={server.name}
                        composer={server.composer}
                        error={form.errors.builds_on}
                    />
                )}
                {!stopped && server && (
                    <div className="max-xl:order-3">
                        <DatabaseFields site={site} server={server} />
                    </div>
                )}
                {!stopped && site.redis.offered && <RedisFields site={site} className="max-xl:order-3" />}
            </div>
            <NewSiteAside site={site} />
            {!stopped && (
                <div className="max-xl:order-6 max-xl:col-span-full max-sm:[&_.action-bar>*]:flex-1!">
                    {missing && (
                        <p id={missingId} className="mb-2 text-[12.5px] text-pretty text-fg-muted sm:text-right">
                            {missing}
                        </p>
                    )}
                    <ActionBar cancel={start.cancel} busy={form.processing}>
                        <Button
                            type="submit"
                            icon="site"
                            variant="primary"
                            disabled={!reading.hasBranch || reading.waiting || !start.ready.length}
                            loading={form.processing}
                            loadingText="Creating"
                            aria-describedby={missing ? missingId : undefined}
                        >
                            Create site
                        </Button>
                    </ActionBar>
                </div>
            )}
        </form>
    );
}

function SiteDetails(page: SiteCreatePageProps) {
    const site = useNewSite(page);
    const { silence } = site;
    return (
        <>
            {site.start.closed && !site.server && (
                <Banner>New sites are turned off on the server you chose, so pick another server.</Banner>
            )}
            {silence.server && silence.server !== site.form.errors.server_id && (
                <Banner>{silence.server} You can also pick another server.</Banner>
            )}
            {/* With a server it stands in the field of the database server. */}
            {silence.host && !site.server && <Banner>{silence.host}</Banner>}
            {!page.github_connected ? (
                <NoGitHub site={site} />
            ) : !site.form.data.repository ? (
                <ChooseRepository site={site} />
            ) : (
                <NewSiteForm site={site} page={page} />
            )}
        </>
    );
}

function PreparingSiteServer(props: ComponentProps<typeof PreparingServer>) {
    const parts = ['servers', 'closed_panel_server', 'github_connected', 'fleet', 'first_run'];
    useLivePoll(!props.failed, 2000, parts);
    // Somebody else can try again.
    useLivePoll(props.failed, 10_000, parts, 'pause');
    return <PreparingServer {...props} />;
}

function StartSite(page: SiteCreatePageProps) {
    const only = page.servers.length === 1 ? page.servers[0] : undefined;
    if (!page.servers.length) {
        return page.local_server ? (
            <WhereSitesRun server={page.local_server} next="here" />
        ) : (
            <NoServer onlyDatabases={Boolean(page.has_database_servers)} closedPanel={page.closed_panel_server} />
        );
    }
    if (only?.local_setup) {
        return <PreparingSiteServer id={only.id} failed={only.status === 'failed'} {...only.local_setup} />;
    }
    return <SiteDetails {...page} />;
}

export default function SitesCreate(page: SiteCreatePageProps) {
    return (
        <>
            <PageHeader
                icon="site"
                crumbs={[{ label: 'Sites', href: '/sites' }, { label: 'Create a site' }]}
                title="Create a site"
            />
            {!page.site_names.length && <FirstSiteWay at={page.servers.some(isReady) ? 1 : 0} />}
            <StartSite {...page} />
        </>
    );
}
