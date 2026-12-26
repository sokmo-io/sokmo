// @vitest-environment happy-dom
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';

import type { SshAccess } from '@/types/pages';

import { SshAccessCard } from './SshAccessCard';

vi.mock('@/hooks/useWide', () => ({ useRoomy: () => true }));

const WENT_BACK = 'Sokmo went back to an older copy of itself.';
const show = (changed: Partial<SshAccess>) =>
    renderToStaticMarkup(
        <SshAccessCard
            siteId="a"
            canManage
            access={{
                shared_sites: [],
                user: 'sokmo-news',
                host: '203.0.113.10',
                port: 22,
                agent: true,
                keys: [{ id: 'k', name: 'Laptop', fingerprint: 'SHA256:abc', owner: 'Sam', direct: true, via: [] }],
                available: [],
                pending: false,
                error: null,
                ...changed,
            }}
        />,
    );

it('says when a change was left open by a restore of the panel', () => {
    // The numbers are the same after a restore, so nothing is pending.
    const page = show({ error: WENT_BACK });
    expect(page).toContain(WENT_BACK);
    expect(page).toContain('Sokmo sends the whole list again');
    expect(page).not.toContain('Sokmo retries every five minutes');
});

it('says it once while Sokmo still tries, and nothing when all is well', () => {
    const page = show({ pending: true, error: 'The server did not answer' });
    expect(page).toContain('Last attempt: The server did not answer');
    expect(page).not.toContain('Sokmo sends the whole list again');
    expect(show({})).not.toContain('Sokmo sends the whole list again');
});
