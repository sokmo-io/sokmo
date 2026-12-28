import { ActionBar } from '@/components/ActionBar';
import { NewSiteBuild } from '@/components/build/NewSiteBuild';
import { Button } from '@/components/Button';
import { ChooseRepository, NoGitHub, NoServer } from '@/components/new-site/BeforeTheForm';
import { DatabaseFields } from '@/components/new-site/DatabaseFields';
import { DetailsCard } from '@/components/new-site/DetailsCard';
import { FoundCard } from '@/components/new-site/FoundCard';
import { NewSiteAside } from '@/components/new-site/NewSiteAside';
import { RedisFields } from '@/components/new-site/RedisFields';
import { useNewSite, type NewSite } from '@/components/new-site/useNewSite';
import { PageHeader } from '@/components/PageHeader';
import type { SiteCreatePageProps } from '@/types/pages';

function NewSiteForm({ site, page }: { site: NewSite; page: SiteCreatePageProps }) {
    const { form, stopped, builds_on, server, start, reading } = site;
    const { source } = reading;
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
                {!stopped && builds_on && (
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
                        server={server?.name}
                        composer={server?.composer}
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
                    <ActionBar cancel={start.cancel} busy={form.processing}>
                        <Button
                            type="submit"
                            icon="site"
                            variant="primary"
                            disabled={!reading.hasBranch || reading.waiting || !start.ready.length}
                            loading={form.processing}
                            loadingText="Creating"
                        >
                            Create site
                        </Button>
                    </ActionBar>
                </div>
            )}
        </form>
    );
}

export default function SitesCreate(page: SiteCreatePageProps) {
    const site = useNewSite(page);
    return (
        <>
            <PageHeader
                icon="site"
                crumbs={[{ label: 'Sites', href: '/sites' }, { label: 'New site' }]}
                title="Create a site"
            />
            {!page.servers.length ? (
                <NoServer onlyDatabases={Boolean(page.has_database_servers)} />
            ) : !page.github_connected ? (
                <NoGitHub site={site} />
            ) : !site.form.data.repository ? (
                <ChooseRepository site={site} />
            ) : (
                <NewSiteForm site={site} page={page} />
            )}
        </>
    );
}
