import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vite-plus/test';

import type { LaravelSupport, Runtime } from '@/types/models';

import { LaravelSecurity } from './LaravelSecurity';

const markup = (support?: Partial<LaravelSupport>, major = 12, runtime: Runtime = 'php') =>
    renderToStaticMarkup(
        <LaravelSecurity
            site={{
                runtime,
                laravel_major: major,
                laravel_support: support && { until: '2027-02-24', state: 'supported', newer: 13, ...support },
            }}
        />,
    );
const text = (...site: Parameters<typeof markup>) => markup(...site).replace(/<[^>]*>/g, '');

it('says nothing without a known end date or outside Laravel on PHP', () => {
    expect(text(undefined, 14)).toBe('');
    expect(text({ state: 'ended' }, 12, 'rust')).toBe('');
    expect(renderToStaticMarkup(<LaravelSecurity site={{ runtime: 'php' }} />)).toBe('');
});

it('gives the full date even before the last two months and through the last day', () => {
    expect(text({ state: 'supported' })).toBe('Laravel 12 gets security fixes until 24 February 2027.');
    expect(text({ state: 'ending' })).toBe(
        'Laravel 12 gets security fixes until 24 February 2027. Update the app to Laravel 13 before then.',
    );
    expect(text({ until: '2028-03-17', newer: null }, 13)).toBe('Laravel 13 gets security fixes until 17 March 2028.');
});

it('gives one next step after the last day', () => {
    expect(text({ state: 'ended' })).toBe(
        'Laravel 12 got its last security fixes on 24 February 2027. Update the app to Laravel 13 and deploy it.',
    );
    expect(text({ state: 'ended', newer: null }, 13)).toContain('Update the app to a newer version of Laravel');
});

it('has the mark of a warning as soon as there is something to do', () => {
    const mark = (state: LaravelSupport['state']) => markup({ state }).split('<b')[0];
    expect(mark('ending')).toBe(mark('ended'));
    expect(mark('supported')).not.toBe(mark('ended'));
});
