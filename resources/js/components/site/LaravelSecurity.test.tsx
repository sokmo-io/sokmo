import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';

import type { LaravelSupport } from '@/types/models';

import { LaravelSecurity } from './LaravelSecurity';

vi.mock('@inertiajs/react', () => ({ Link: 'a', router: {}, usePage: () => ({ url: '/', props: {} }) }));

const text = (support?: Partial<LaravelSupport>, major = 12) =>
    renderToStaticMarkup(
        <LaravelSecurity
            site={{
                laravel_major: major,
                laravel_support: support && { until: '2020-02-24', state: 'supported', newer: 13, ...support },
            }}
        />,
    )
        .replace(/<title>.*?<\/title>/g, '')
        .replace(/<[^>]*>/g, '');

it('says nothing while the version has time, or when Sokmo does not know it', () => {
    expect(text({ state: 'supported' })).toBe('');
    expect(text(undefined, 14)).toBe('');
});

it('says until when, and after that day what to do', () => {
    expect(text({ state: 'ending' })).toBe(
        'Laravel 12 gets security fixes until 24 Feb 2020. Plan the update to Laravel 13 by then. Nothing changes by itself.',
    );
    expect(text({ state: 'ended' })).toBe(
        'Laravel 12 gets no security fixes any more. The last day was 24 Feb 2020. Sokmo does not stop the site. Update the app to Laravel 13 and deploy it.',
    );
    expect(text({ state: 'ended', newer: null }, 13)).toContain('Update the app to a newer version of Laravel');
});
