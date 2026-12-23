import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';

import type { AppNews as News } from '@/types/pages';

import { AppNews } from './AppNews';

vi.mock('@inertiajs/react', () => ({ Link: 'a', usePage: () => ({ url: '/', props: {} }) }));

const text = (news: Partial<News>) =>
    renderToStaticMarkup(
        <AppNews siteId="shop" news={{ sha: 'a1b2c3d', live: true, php: null, queue: null, ...news }} />,
    ).replace(/<[^>]*>/g, '');
const php = { runs: '8.4', asked: '^8.5', blocked_by: null, suggested: '8.5' };

it('says in one line what the app asks for now', () => {
    expect(text({ php })).toBe('Release a1b2c3d asks for PHP ^8.5. This site runs 8.4.Change to PHP 8.5');
    expect(text({ php: { ...php, blocked_by: 'acme/stock', suggested: null } })).toBe(
        'In release a1b2c3d the package acme/stock does not accept PHP 8.4, which this site runs.Open PHP',
    );
    expect(text({ queue: { workers: 1, sync: false } })).toBe(
        'Release a1b2c3d began to use a queue. 1 worker runs its jobs.Open queue',
    );
    expect(text({ queue: { workers: 2, sync: true } })).toContain('QUEUE_CONNECTION is sync');
});
