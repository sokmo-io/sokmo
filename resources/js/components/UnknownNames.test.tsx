import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';

import { LastBuilds } from '@/components/build/LastBuilds';
import Notifications from '@/pages/Notifications/Index';
import { BackupsPanel } from '@/pages/Sites/Backups';
import type { SharedProps } from '@/types/shared';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    usePage: () => ({
        url: '/notifications',
        flash: {},
        props: {
            team: { id: 'a', name: 'Team' },
            teams: [{ id: 'a', name: 'Team', role: 'owner' }],
            auth: { user: { id: 1, name: 'Ada', email: 'ada@example.com' } },
        } satisfies Partial<SharedProps>,
    }),
}));

const at = '2026-12-22T01:00:00Z';

it('names an unknown state in the last builds', () => {
    const html = renderToStaticMarkup(
        <LastBuilds
            builds={[
                {
                    deployment_id: 'one',
                    sha: 'ab12345',
                    state: 'unknown',
                    at,
                    total_ms: null,
                    peak_mib: null,
                    steps: {},
                },
            ]}
        />,
    );
    expect(html).toContain('ab12345 Unknown');
    expect(html).not.toContain('undefined');
});

it('shows an unknown delivery without promising to send it', () => {
    const html = renderToStaticMarkup(
        <Notifications
            channels={[]}
            event_types={[]}
            deliveries={[
                {
                    id: 1,
                    channel_id: 1,
                    channel_name: 'On call',
                    channel_type: 'email',
                    event: 'site_down',
                    title: 'Shop is down',
                    status: 'unknown',
                    attempts: 1,
                    created_at: at,
                },
            ]}
            channel_types={[]}
            can_manage
        />,
    );
    expect(html).toContain('Unknown');
    expect(html).not.toContain('Sending');
});

it('says when the reason for a temporary database is unknown', () => {
    const html = renderToStaticMarkup(
        <BackupsPanel
            siteId="shop"
            siteName="Shop"
            ready
            backups={{
                plan: null,
                needs_agent: null,
                rows: [],
                total: 0,
                nights: [],
                tests: {
                    passed: null,
                    last: null,
                    failed: null,
                    running: null,
                    next_at: null,
                    weeks: [],
                    overdue: false,
                    refused: null,
                },
                disk: null,
                restore: null,
                leftovers: [{ name: 'temporary', server: 'db', reason: 'unknown' }],
                last_good: null,
                backup_key: null,
                can_download_key: false,
                code: 'acme/shop',
                app_key: null,
                storage: [],
                can_start: true,
                can_manage: true,
            }}
        />,
    );
    expect(html).toContain('The reason is unknown. Update Sokmo');
});
