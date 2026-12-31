import type { SiteDetail } from '@/types/models';
import type { SiteShowPageProps } from '@/types/pages';

import { underWay } from './status';

/** What a site can do now, decided once for its buttons, shortcuts, banners and empty pages. */
export interface Readiness {
    removing: boolean;
    deploying: boolean;
    environmentPending: boolean;
    setup: NonNullable<SiteDetail['setup_status']>;
    setupBusy: boolean;
    /** The server has the site as the panel knows it, so its processes can be restarted. */
    setupDone: boolean;
    /** What a banner says about the setup. Once a removal has begun, only that counts. */
    setupNews: Exclude<NonNullable<SiteDetail['setup_status']>, 'ok' | 'unknown'> | null;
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
    const removing = Boolean(site.removing || site.finish_removal);
    const needsSetup = setup === 'ok' && !removing && (site.set_up === false || Boolean(database_host?.needs_setup));
    return {
        removing,
        deploying: site.status === 'deploying' || deployments.some(underWay),
        environmentPending: site.environment_status === 'pending',
        setup,
        setupBusy: setup === 'running' || setup === 'pending' || setup === 'unknown',
        setupDone: setup === 'ok' && !removing,
        setupNews: setup === 'ok' || setup === 'unknown' || removing ? null : setup,
        needsSetup,
        // The two come with different polls, and must not say the opposite.
        setUp:
            !removing &&
            (needsSetup ? Boolean(site.release_id) : (site.set_up ?? (setup === 'ok' || Boolean(site.release_id)))),
        beforeFirst: !site.release_id && !site.release_unknown && deployments.length === 0,
    };
}
