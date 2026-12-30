import { expect, expectTypeOf, it } from 'vite-plus/test';

import { siteDetail } from './siteTesting';
import type { SiteDetail } from '@/types/models';

import {
    changesWhileWorking,
    siteLook,
    siteParts,
    siteTabAsks,
    siteTabAt,
    siteTabFollows,
    siteTabLabel,
    siteTabVisit,
} from './siteParts';

const site = siteDetail();
const marks = (more: Partial<SiteDetail>) =>
    siteParts({ ...site, ...more })
        .filter((part) => part.count)
        .map((part) => `${part.label} ${part.count!.value}`);

it('gives every part an address and finds the part of an address', () => {
    for (const { tab, href } of siteParts(site)) expect(siteTabAt('shop', `${href}?a=1#b`)).toBe(tab);
    expect(siteTabAt('shop', '/sites/shop/nope')).toBeNull();
    expect(siteTabAt('shop', '/sites/blog/logs')).toBeNull();
    expect(siteTabAt('shop', '/deployments/one')).toBeNull();
});

it('knows the page of the build, which stands in the settings and not in the menu', () => {
    expect(siteTabAt('shop', '/sites/shop/build')).toBe('build');
    expect(siteTabLabel('build')).toBe('Build');
    expect(siteTabVisit('build').only).toContain('build');
    expect(siteParts({ ...site, runtime: 'php' }).map((part) => part.tab)).not.toContain('build');
});

it('has a page for PHP only for a site that runs it', () => {
    const tabs = (runtime: SiteDetail['runtime']) => siteParts({ ...site, runtime }).map((part) => part.tab);
    expect(tabs('php')).toContain('php');
    expect(tabs('rust')).not.toContain('php');
});

it('has a page for Protection only when the server knows it, and asks for it only there', () => {
    const tabs = (protection: SiteDetail['protection']) => siteParts({ ...site, protection }).map((part) => part.tab);
    expect(tabs('off')).toContain('protection');
    expect(tabs(null)).not.toContain('protection');
    const to_look_at = { deploy: false, backup: false, restore_test: false, worker: false, protection: true };
    expect(marks({ protection: 'on', to_look_at })).toEqual(['Protection 1']);
    expect(siteTabVisit('protection').only).toContain('protection');
    expect(siteTabVisit('settings').only).not.toContain('protection');
});

it('marks a part only when somebody has to look at it', () => {
    const fine = site.to_look_at;
    expect(marks({})).toEqual([]);
    expect(marks({ to_look_at: fine, environment_status: 'pending' })).toEqual([]);
    expect(
        marks({
            to_look_at: { deploy: true, backup: true, restore_test: true, worker: true, protection: false },
            environment_status: 'failed',
        }),
    ).toEqual(['Deployments 1', 'Environment 1', 'Backups 2', 'Queue 1']);
});

it('asks for the backups together with whether there is a database', () => {
    expect(siteTabVisit('backups').only).toEqual(expect.arrayContaining(['backups', 'database_choice']));
});

it('asks for the checks, the outage and the usual times together, so that they are of one moment', () => {
    const together = expect.arrayContaining(['site', 'pulse', 'outage', 'answers_day']);
    expect(siteTabVisit('overview').only).toEqual(together);
    expect(siteTabAsks('overview')).toEqual(together);
    expect(siteTabFollows('overview')).toEqual(together);
    expect(changesWhileWorking).toEqual(together);
});

it('opens a part at once with the title that the server will give it', () => {
    const open = (tab: 'logs' | 'overview', title: string) => {
        const props = siteTabVisit(tab).pageProps as (current: object) => Record<string, unknown>;
        return props({ kept: 1, tab: 'queue', head: [`<title data-inertia="title">${title}</title>`] });
    };
    expect(open('logs', 'Queue of shop')).toEqual({
        kept: 1,
        tab: 'logs',
        head: ['<title data-inertia="title">Logs of shop</title>'],
    });
    expect(open('overview', 'Queue of Logs of old')).toMatchObject({
        head: ['<title data-inertia="title">Logs of old</title>'],
    });
    expect(open('logs', '$1 shop')).toMatchObject({ head: ['<title data-inertia="title">Logs of $1 shop</title>'] });
});

it('asks for what the server sends only with the part that shows it', () => {
    expect(siteTabVisit('overview').only).toEqual(expect.arrayContaining(['what_changed', 'php_limit', 'app_news']));
    expect(siteTabVisit('php').only).toEqual(expect.arrayContaining(['php_values', 'php_extensions']));
    expect(siteTabVisit('backups').only).toContain('backups');
    expect(siteTabVisit('settings').only).toEqual(expect.arrayContaining(['database_copy', 'instead_sites']));
    expect(siteTabVisit('environment').only).toContain('storage_connections');
});

it('says when the environment still has to be applied', () => {
    expect(siteLook({ ...site, environment_status: 'pending' })).toMatchObject({ tone: 'info' });
    expect(siteLook({ ...site, status: 'down', environment_status: 'pending' })).toMatchObject({ tone: 'bad' });
});

it('always gets the setup state, release, protection and menu flags with a site', () => {
    expectTypeOf<SiteDetail>().toExtend<
        Required<Pick<SiteDetail, 'setup_status' | 'release_id' | 'protection' | 'to_look_at'>>
    >();
    expectTypeOf<SiteDetail['to_look_at']>().toExtend<{ protection: boolean }>();
});
