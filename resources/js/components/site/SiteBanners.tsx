import { Button } from '@/components/Button';
import { Banner } from '@/components/FormAlert';
import type { SiteDetail } from '@/types/models';
import type { SiteShowPageProps } from '@/types/pages';
import { canRemove, SiteRemoval } from './SiteRemoval';
import type { SiteSetup } from './useSiteSetup';

export function RemovalFailed({
    page,
    setup,
    needsSetup,
    canManage,
}: {
    page: SiteShowPageProps;
    setup: SiteSetup;
    needsSetup: boolean;
    canManage: boolean;
}) {
    const { site, database_host } = page;
    return (
        <Banner
            tone="danger"
            role="alert"
            title="Site deletion failed"
            actions={
                canManage && (
                    <>
                        {needsSetup && (
                            <Button
                                size="sm"
                                variant="default"
                                icon="settings"
                                onClick={() => setup.run()}
                                loading={setup.starting || setup.asked}
                                loadingText="Starting"
                            >
                                Run setup
                            </Button>
                        )}
                        {canRemove(page) && <SiteRemoval {...page} />}
                    </>
                )
            }
        >
            {[...new Set([site.finish_removal, site.removal_error])].filter(Boolean).join(' ')}
            {needsSetup && (
                <>
                    {' '}
                    {database_host?.may_be_open
                        ? 'This site may have no database until its setup runs again.'
                        : 'This site has no database until its setup runs again.'}
                    {setup.error && ` ${setup.error}`}
                </>
            )}
        </Banner>
    );
}

export function SiteUnknown({ language = false }: { language?: boolean }) {
    return (
        <Banner title={language ? 'The language of this site is unknown' : 'The status of the site setup is unknown'}>
            A newer version of Sokmo saved it. Update Sokmo to change this site.
        </Banner>
    );
}

export function RepositoryLost({ site, canManage }: { site: SiteDetail; canManage: boolean }) {
    return (
        <Banner
            tone="warning"
            title={`Sokmo can no longer reach ${site.repository} on GitHub`}
            actions={
                canManage && (
                    <Button size="sm" variant="default" href="/github">
                        GitHub connection
                    </Button>
                )
            }
        >
            The site keeps running, but new builds do not go live.{' '}
            {canManage
                ? 'Give the GitHub App access to this repository again.'
                : 'Ask an owner or admin to give the GitHub App access to this repository again.'}
        </Banner>
    );
}
