import { expect, it } from 'vite-plus/test';

import { siteDetail } from './siteTesting';
import type { SiteDetail } from '@/types/models';
import type { SiteShowPageProps } from '@/types/pages';

import { siteReadiness } from './siteReadiness';

const ready = (site: Partial<SiteDetail>, needs_setup: boolean) =>
    siteReadiness({
        site: siteDetail(site),
        deployments: [],
        database_host: { needs_setup },
    } as unknown as SiteShowPageProps);

it('never asks for a setup and allows a first deploy at once, also with one old answer', () => {
    for (const set_up of [true, false])
        for (const old of [true, false]) {
            const { needsSetup, setUp } = ready({ set_up }, old);
            expect(setUp).toBe(!needsSetup);
        }
});

it('waits for a deploy with an unknown status until it has ended', () => {
    const site = siteDetail({ release_id: 1 });
    const deploying = (finished_at?: string) =>
        siteReadiness({ site, deployments: [{ status: 'unknown', finished_at }] } as unknown as SiteShowPageProps)
            .deploying;
    expect(deploying()).toBe(true);
    expect(deploying('2026-12-25T10:00:00Z')).toBe(false);
});

it('keeps a site busy while only a newer panel knows how far its setup is', () => {
    const { setupBusy, setupDone, setupNews } = ready({ setup_status: 'unknown', release_id: 1 }, false);
    expect({ setupBusy, setupDone, setupNews }).toEqual({ setupBusy: true, setupDone: false, setupNews: null });
});

it('lets a live site deploy while its database login needs a new setup', () => {
    expect(ready({ set_up: true, release_id: 1 }, true)).toMatchObject({ needsSetup: true, setUp: true });
});

it('cannot set up or deploy a partly removed site even with an older database answer', () => {
    const partial = { finish_removal: 'Retry deletion.', set_up: false, release_id: 1 };
    expect(ready(partial, true)).toMatchObject({ needsSetup: false, setUp: false });
});
