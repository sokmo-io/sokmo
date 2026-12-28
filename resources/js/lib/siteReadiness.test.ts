import { expect, it } from 'vite-plus/test';

import type { SiteShowPageProps } from '@/types/pages';

import { siteReadiness } from './siteReadiness';

const ready = (site: object, needs_setup: boolean) =>
    siteReadiness({
        site: { setup_status: 'ok', ...site },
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

it('lets a live site deploy while its database login needs a new setup', () => {
    expect(ready({ set_up: true, release_id: 1 }, true)).toMatchObject({ needsSetup: true, setUp: true });
});
