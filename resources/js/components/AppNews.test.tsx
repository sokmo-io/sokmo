import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';

import type { AppNews as News, QueueDriver } from '@/types/pages';

import { AppNews, RanOut } from './AppNews';

vi.mock('@inertiajs/react', () => ({ Link: 'a', router: {}, usePage: () => ({ url: '/', props: {} }) }));

const text = (news: Partial<News>, canManage = true) =>
    renderToStaticMarkup(
        <AppNews
            siteId="shop"
            canManage={canManage}
            news={{ sha: 'a1b2c3d', live: true, php: null, extensions: [], failing: [], queue: null, ...news }}
        />,
    ).replace(/<[^>]*>/g, '');
const php = { runs: '8.4', asked: '^8.5', blocked_by: null, suggested: '8.5' };

it('says in one line what the app asks for now', () => {
    expect(text({ php })).toBe('Release a1b2c3d asks for PHP ^8.5. This site runs 8.4.Change to PHP 8.5');
    expect(text({ php: { ...php, blocked_by: 'acme/stock', suggested: null } })).toBe(
        'In release a1b2c3d the package acme/stock does not accept PHP 8.4, which this site runs.Open PHP',
    );
    expect(text({ queue: { workers: 1, driver: 'sqs', waits_for_restart: false } })).toBe(
        'Release a1b2c3d began to use a queue. 1 worker runs its jobs.Open queue',
    );
    expect(text({ queue: { workers: 1, driver: 'redis', waits_for_restart: true } })).toBe(
        'Release a1b2c3d began to use a queue. QUEUE_CONNECTION has changed, and the app uses the new one after a restart or a deploy.Open environment',
    );
    const without = (driver: QueueDriver) => text({ queue: { workers: 2, driver, waits_for_restart: false } });
    expect(without('sync')).toContain('QUEUE_CONNECTION is sync, so its jobs run inside the web request.');
    expect(without('deferred')).toBe(
        'Release a1b2c3d began to use a queue. QUEUE_CONNECTION is deferred, so its jobs run right after the web request, without a worker.Open environment',
    );
    expect(without('background')).toContain('after the web request in a process of their own, without a worker.');
    expect(without('discard')).toContain('so its jobs are thrown away.');
});

it('names an extension that PHP does not load, with a button that tries it again', () => {
    const imagick = { id: 'imagick', name: 'imagick', by: 'acme/images' };
    const gmp = { id: 'gmp', name: 'gmp', by: 'composer.json' };
    expect(text({ failing: [imagick] })).toBe(
        'PHP does not load the extension imagick, which the package acme/images needs. Parts of the app can fail.Try againStarting',
    );
    expect(text({ failing: [imagick, gmp] }, false)).toBe(
        'PHP does not load the extensions imagick and gmp, which release a1b2c3d needs. Parts of the app can fail.',
    );
});

it('names the extensions that the site lacks, with a button for the ones that can be added', () => {
    const imagick = { id: 'imagick', name: 'imagick', by: 'acme/images' };
    const acme = { id: null, name: 'acme', by: 'composer.json' };
    expect(text({ extensions: [imagick] })).toBe(
        'In release a1b2c3d the package acme/images needs the PHP extension imagick. This site does not have it.Add imagick',
    );
    expect(text({ extensions: [imagick] }, false)).not.toContain('Add');
    expect(text({ extensions: [acme] })).toBe('Release a1b2c3d needs the PHP extension acme. Sokmo does not offer it.');
    expect(text({ extensions: [acme, imagick] })).toContain('needs the PHP extensions acme and imagick.');
});

it('says that PHP ended requests, and leads to the value that decides it', () => {
    const html = (of: 'memory' | 'seconds', count?: number) =>
        renderToStaticMarkup(<RanOut siteId="shop" limit={{ of, count, last: new Date().toISOString() }} />);
    const said = (of: 'memory' | 'seconds', count?: number) => html(of, count).replace(/<[^>]*>/g, '');
    expect(said('memory', 3)).toContain('3 requests ran out of memory, and their visitors got an error page. Last ');
    expect(said('seconds', 1)).toContain(
        '1 request took too long, so PHP stopped it and the visitor got an error page. Last ',
    );
    expect(html('memory', 3)).toContain('href="/sites/shop/php"');
    // An older agent does not know how many came after the values changed.
    expect(said('memory')).toContain('Requests ran out of memory since the values changed, and their visitors got');
    expect(said('seconds')).toContain('Requests took too long since the values changed, so PHP stopped them and');
});
