import type { SiteDetail } from '@/types/models';
import type { SiteShowPageProps } from '@/types/pages';

/** What a site can do now, decided once for its buttons, shortcuts, banners and empty pages. */
export interface Readiness {
    deploying: boolean;
    environmentPending: boolean;
    setup: NonNullable<SiteDetail['setup_status']>;
    setupBusy: boolean;
    /** The setup ended well, but a removal that stopped closed the login of the database since then. */
    needsSetup: boolean;
    /** Before the first setup ends there is nothing to deploy to. Later a setup only writes new settings. */
    setUp: boolean;
    /** Until the first deploy a checklist leads, and it holds the only deploy button. */
    beforeFirst: boolean;
}

export function siteReadiness({
    site,
    deployments,
    database_host,
}: Pick<SiteShowPageProps, 'site' | 'deployments' | 'database_host'>): Readiness {
    const setup = site.setup_status ?? 'ok';
    const needsSetup =
        setup === 'ok' && !site.removing && (site.set_up === false || Boolean(database_host?.needs_setup));
    return {
        deploying:
            site.status === 'deploying' || deployments.some((d) => d.status === 'running' || d.status === 'queued'),
        environmentPending: site.environment_status === 'pending',
        setup,
        setupBusy: setup === 'running' || setup === 'pending',
        needsSetup,
        // The two come with different polls, and must not say the opposite.
        setUp: needsSetup ? Boolean(site.release_id) : (site.set_up ?? (setup === 'ok' || Boolean(site.release_id))),
        beforeFirst: !site.release_id && !site.release_unknown && deployments.length === 0,
    };
}
