// @vitest-environment happy-dom
import { http, router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi, type MockInstance } from 'vite-plus/test';

import BackupsIndex from '@/pages/Backups/Index';
import { BackupsPanel } from '@/pages/Sites/Backups';
import type { Backup, BackupNight, BackupPlan, BackupSite, RestoreTests } from '@/types/models';
import type { BackupsIndexPageProps, SiteBackups } from '@/types/pages';
import { choices, pick, picker } from './pickerTesting';

const page = vi.hoisted(() => ({
    url: '/backups',
    flash: {},
    props: { auth: { user: { name: 'Ada' } }, team: { id: 'a' }, teams: [{ id: 'a', name: 'Team', role: 'owner' }] },
}));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => page,
}));

const saved: Backup = {
    id: 'backup-1',
    site_id: 'site-1',
    site_name: 'Shop',
    domain: 'shop.example.com',
    database: 'shop_example_com',
    status: 'succeeded',
    error: null,
    actor: 'Ada',
    bytes: 5_000_000,
    postgres_version: 18,
    program: 'postgresql',
    release: null,
    unsteady: [],
    restore_off: null,
    storage: 'Offsite',
    bucket: 'acme-files',
    object_key: 'sokmo/backups/shop.example.com/2026.dump.age',
    file_name: 'shop.example.com-2026.dump.age',
    trigger: 'manual',
    attempt: 1,
    deploy_stops: 0,
    start_after: null,
    created_at: '2026-12-22T01:00:00Z',
    started_at: '2026-12-22T01:00:00Z',
    finished_at: '2026-12-22T01:02:00Z',
    tested_at: null,
    tested_tables: null,
    tested_rows: null,
    stopped_at: null,
    room_needed: null,
};
const key = { public_key: 'age1example', downloaded_at: '2026-12-01T00:00:00Z' };
const buckets = [
    { id: 'one', name: 'Offsite', bucket: 'acme-files', prefix: null },
    { id: 'two', name: 'Second', bucket: 'acme-more', prefix: 'shop' },
];
const props: BackupsIndexPageProps = {
    view: 'history',
    sites: [],
    nights: { zone: 'UTC', dates: [], reasons: [] },
    summary: null,
    new_sites: null,
    without_database: 0,
    storage: buckets,
    can_plan: true,
    backups: [saved],
    newer_page: null,
    older_page: null,
    backup_key: key,
    can_download_key: true,
    can_stop: true,
    can_manage: true,
};
const tab: SiteBackups = {
    plan: null,
    needs_agent: null,
    rows: [],
    total: 0,
    nights: [],
    tests: { passed: null, last: null, running: null, next_at: null, weeks: [], overdue: false, refused: null },
    disk: null,
    restore: null,
    last_good: null,
    backup_key: key,
    can_download_key: true,
    app_key: 'saved',
    storage: buckets,
    can_start: true,
    can_manage: true,
};

let root: Root;
let reload: MockInstance<typeof router.reload>;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    reload = vi.spyOn(router, 'reload').mockImplementation(() => {});
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

const text = () => document.body.textContent ?? '';
const button = (label: string) =>
    Array.from(document.querySelectorAll('button')).find((item) => item.textContent?.trim().startsWith(label));
const dialog = () => document.querySelector('dialog[open]');
const actions = () =>
    Array.from(dialog()!.querySelectorAll('button:not([aria-label])')).map((item) => item.textContent);
const openCopy = () => act(() => document.querySelector<HTMLElement>('ol button[aria-haspopup="dialog"]')!.click());
const inDialog = (label: string) =>
    act(() =>
        Array.from(dialog()!.querySelectorAll('button'))
            .find((item) => item.textContent?.trim().startsWith(label))!
            .click(),
    );

it('asks for the key first, and saves it as a file without showing it', async () => {
    const request = vi
        .spyOn(http.getClient(), 'request')
        .mockResolvedValue({ status: 200, headers: {}, data: '{"name":"key.txt","content":"THE SECRET"}' });
    const save = vi.spyOn(URL, 'createObjectURL').mockReturnValue('blob:key');
    act(() => root.render(<BackupsIndex {...props} backups={[]} backup_key={null} />));
    expect(text()).toContain('Save your backup key first');
    await act(async () => button('Download the key')!.click());
    expect(request.mock.calls[0][0]).toMatchObject({ method: 'post', url: '/backups/key' });
    expect(await (save.mock.calls[0][0] as Blob).text()).toBe('THE SECRET');
    expect(document.documentElement.outerHTML).not.toContain('THE SECRET');
    expect(reload).toHaveBeenCalledWith({ only: ['backup_key'] });

    act(() => root.render(<BackupsIndex {...props} backups={[]} backup_key={null} can_download_key={false} />));
    expect(text()).toContain('The owner must save the backup key first');
    expect(button('Download the key')).toBeUndefined();
});

it('keeps the list calm, and opens the way, the facts and the actions of a copy', () => {
    act(() => root.render(<BackupsIndex {...props} />));
    const row = document.querySelector('[aria-label="Backup of shop.example.com"]')!;
    expect(row.textContent).toContain('Saved');
    expect(row.textContent).not.toContain('acme-files');
    openCopy();
    expect(dialog()!.textContent).toContain('Not tested yet');
    expect(dialog()!.textContent).toContain('sokmo/backups/shop.example.com/2026.dump.age');
    const stops = Array.from(dialog()!.querySelectorAll('ol[aria-label="The way of this copy"] li'));
    expect(stops.map((stop) => stop.textContent)).toEqual([
        'Databaseshop_example_comPostgreSQL 18',
        expect.stringMatching(/Read and sent in 2\smin$/),
        expect.stringContaining('Offsite (acme-files)'),
    ]);
    expect(actions()).toEqual(['Delete', 'By hand', 'DownloadPreparing', 'Restore']);
    inDialog('By hand');
    expect(text()).toContain('age --decrypt -i sokmo-backup-key.txt -o restore.dump shop.example.com-2026.dump.age');
    expect(text()).toContain('createdb -T template0 shop_example_com_restored');
    expect(text()).toContain('pg_restore --no-owner --no-privileges --exit-on-error -d shop_example_com_restored');
});

it('says what a copy of MySQL is, what it could not hold still, and how to restore it by hand', () => {
    const mysql: Backup = {
        ...saved,
        postgres_version: null,
        program: 'mysql',
        release: '9.7.4',
        unsteady: ['searches', 'logs'],
        restore_off: 'Sokmo cannot restore a backup of MySQL yet.',
        file_name: 'shop.example.com-2026.sql.gz.age',
    };
    act(() => root.render(<BackupsIndex {...props} backups={[mysql]} />));
    openCopy();
    expect(dialog()!.textContent).toContain('shop_example_comMySQL 9.7.4');
    expect(dialog()!.textContent).toContain('2 tables without InnoDB: searches and logs.');
    expect(dialog()!.textContent).toContain('Sokmo cannot restore a backup of MySQL yet.');
    const restore = Array.from(dialog()!.querySelectorAll('button')).find((one) => one.textContent === 'Restore')!;
    expect(restore.disabled).toBe(true);
    inDialog('By hand');
    expect(text()).toContain('a machine with MySQL 9.7 or newer');
    expect(text()).toContain(
        'age --decrypt -i sokmo-backup-key.txt -o restore.sql.gz shop.example.com-2026.sql.gz.age',
    );
    expect(text()).toContain("mysql -e 'CREATE DATABASE shop_example_com_restored CHARACTER SET utf8mb4'");
    expect(text()).toContain('gunzip -c restore.sql.gz | mysql --binary-mode shop_example_com_restored');
    expect(text()).not.toContain('pg_restore');
});

it('shows where a copy stopped, and how a tested one did', () => {
    const failed: Backup = {
        ...saved,
        status: 'failed',
        bytes: null,
        error: 'The bucket refused the key.',
        stopped_at: 'bucket',
    };
    act(() => root.render(<BackupsIndex {...props} backups={[failed]} />));
    openCopy();
    expect(dialog()!.textContent).toContain('Bucket: it stopped here');
    expect(dialog()!.textContent).toContain('The bucket refused the key.');
    expect(actions()).toEqual(['Remove from list', 'Back up now']);
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    inDialog('Back up now');
    submit();
    expect(post.mock.calls[0][0]).toBe('/sites/site-1/backups');
    inDialog('Cancel');
    openCopy();
    inDialog('Remove from list');
    expect(dialog()!.textContent).toContain('It holds no backup.');
    inDialog('Cancel');
    act(() => root.render(<BackupsIndex {...props} backups={[failed]} can_plan={false} />));
    openCopy();
    expect(actions()).toEqual(['Remove from list']);

    const tested: Backup = { ...saved, tested_at: '2026-12-22T09:00:00Z', tested_tables: 64, tested_rows: 1_284_310 };
    act(() => root.render(<BackupsIndex {...props} backups={[tested]} />));
    expect(dialog()!.textContent).toContain('a restore gave 64 tables and 1,284,310 rows.');
});

it('deletes the file, or only the entry', () => {
    const remove = vi.spyOn(router, 'delete').mockImplementation(() => {});
    act(() => root.render(<BackupsIndex {...props} />));
    openCopy();
    inDialog('Delete');
    act(() => button('Delete backup')!.click());
    expect(remove.mock.calls[0]).toMatchObject(['/backups/backup-1', { data: { keep_file: false } }]);
    act(() => document.querySelector<HTMLElement>('input[type="checkbox"], [role="checkbox"]')!.click());
    act(() => button('Remove from list')!.click());
    expect(remove.mock.calls[1]).toMatchObject(['/backups/backup-1', { data: { keep_file: true } }]);
});

it('offers people who only read nothing that changes a backup', () => {
    const running: Backup = { ...saved, id: 'backup-2', status: 'running', finished_at: null };
    act(() => root.render(<BackupsIndex {...props} backups={[saved, running]} can_stop={false} can_manage={false} />));
    expect(button('Stop')).toBeUndefined();
    openCopy();
    expect(actions()).toEqual(['By hand']);
});

it('starts one backup at a time, in the bucket that was chosen', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    act(() => root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={tab} />));
    act(() => button('Back up now')!.click());
    expect(text()).toContain('Bucket acme-files');
    pick('Storage connection', tab.storage[1].name);
    expect(text()).toContain('Bucket acme-more, folder shop');
    act(() => document.querySelector('form')!.requestSubmit());
    expect(post.mock.calls[0]?.slice(0, 2)).toEqual(['/sites/site-1/backups', { storage: 'two' }]);

    const waiting: Backup = { ...saved, status: 'queued', bytes: null, finished_at: null };
    act(() =>
        root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={{ ...tab, rows: [waiting] }} />),
    );
    expect(button('Back up now')!.disabled).toBe(true);
    expect(text()).toContain('A deploy or another backup on the same server goes first.');
});

it('does not offer a backup before there is a key and a bucket', () => {
    act(() =>
        root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={{ ...tab, backup_key: null }} />),
    );
    expect(button('Back up now')).toMatchObject({ disabled: true, title: 'The backup key must be saved first' });
    act(() => root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={{ ...tab, storage: [] }} />));
    expect(button('Back up now')).toBeUndefined();
    expect(text()).toContain('Connect a bucket first');
    act(() => root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={null} />));
    expect(text()).toContain('Reading the backups…');
    expect(text()).not.toContain('No database');
    act(() => root.render(<BackupsPanel siteId="site-1" siteName="Shop" hasDatabase={false} ready backups={null} />));
    expect(text()).toContain('No database');
});

it('asks for the backups again only when the browser brings an old page back', () => {
    const reload = vi.spyOn(router, 'reload').mockImplementation(() => {});
    act(() => root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={tab} />));
    const arrive = (type: string) =>
        document.dispatchEvent(new CustomEvent('inertia:navigate', { detail: { type, page: {} } }));
    arrive('visit');
    expect(reload).not.toHaveBeenCalled();
    arrive('history');
    expect(reload).toHaveBeenCalledExactlyOnceWith({ only: ['backups', 'database_choice'] });
});

const site = (number: number, more: Partial<BackupSite> = {}): BackupSite => ({
    id: `site-${number}`,
    name: `Site ${number}`,
    domain: `site-${number}.example.com`,
    server_id: 'server-1',
    server: 'web-1',
    project_id: 'project-1',
    project: 'Shop',
    state: 'unplanned',
    every: 'off',
    keep_days: null,
    storage: null,
    next_run_at: null,
    last_good_at: null,
    bytes: null,
    needs_agent: null,
    active: null,
    reason: null,
    ...more,
});
const daily: Partial<BackupSite> = { state: 'good', every: 'daily', keep_days: 30, storage: 'two', nights: 'sss' };
const names = () => Array.from(document.querySelectorAll('[role="rowheader"] a')).map((link) => link.textContent);
const radio = (value: string) => document.querySelector<HTMLInputElement>(`input[name="every"][value="${value}"]`)!;
const submit = () => act(() => document.querySelector('form')!.requestSubmit());
const sent = (put: MockInstance<typeof router.put>, call = 0) => put.mock.calls[call]?.slice(0, 2);

it('turns backups on for every site without a schedule, with a suggestion filled in', () => {
    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    const sites = [site(1, daily), site(2), site(3)];
    act(() => root.render(<BackupsIndex {...props} view="sites" sites={sites} without_database={2} />));
    expect(names()).toEqual(['Site 2', 'Site 3', 'Site 1']);
    expect(text()).toContain('2 sites have no schedule');
    expect(text()).toContain('2 more sites are not in this list');
    expect(document.querySelector('input[type="search"]')).toBeNull();
    expect(button('Select')).toBeUndefined();
    act(() => button('Turn on for all 2')!.click());
    submit();
    expect(sent(put)).toEqual([
        '/backup-plans',
        { every: 'daily', keep_days: 14, storage: 'one', sites: ['site-2', 'site-3'], new_sites: true },
    ]);
});

it('filters many sites, and sets the schedule of the ones that were picked', () => {
    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    const sites = [
        ...[1, 2, 3, 4, 5].map((number) => site(number, daily)),
        site(6, { ...daily, state: 'problem', reason: 'The disk is full.', nights: 'ssf' }),
        site(7, { server: 'web-2' }),
    ];
    act(() => root.render(<BackupsIndex {...props} view="sites" sites={sites} />));
    expect(names()[0]).toBe('Site 6');
    expect(text()).toContain('The disk is full.');
    act(() => button('Saved')!.click());
    expect(names()).toEqual(['Site 1', 'Site 2', 'Site 3', 'Site 4', 'Site 5']);
    act(() => button('Select')!.click());
    act(() => button('Select all 5')!.click());
    act(() => button('Set schedule')!.click());
    expect(radio('daily').checked).toBe(true);
    expect(picker('Keep each backup for').textContent).toContain('30 days');
    act(() => radio('off').click());
    submit();
    expect(sent(put)![1]).toMatchObject({ every: 'off', sites: ['site-1', 'site-2', 'site-3', 'site-4', 'site-5'] });
});

it('offers a shorter time only to people who may delete backups', () => {
    const plan: BackupPlan = {
        every: 'daily',
        keep_days: 30,
        storage: 'one',
        storage_name: 'Offsite',
        time_zone: 'Asia/Kuala_Lumpur',
        next_run_at: '2026-12-23T18:00:00Z',
        turned_on_by: 'Ada',
        state: 'problem',
        failing: true,
        keeps_old: 'backup',
    };
    const open = (can_manage: boolean) => {
        act(() =>
            root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={{ ...tab, plan, can_manage }} />),
        );
        act(() => button('Change')!.click());
        return choices('Keep each backup for', 'disabled');
    };
    expect(open(false)).toEqual(['7 days', '14 days']);
    expect(text()).toContain('Only an admin can choose a shorter time');
    expect(text()).toContain('Until a new backup works, Sokmo deletes no old ones.');
    act(() => root.unmount());
    root = createRoot(document.body.appendChild(document.createElement('div')));
    expect(open(true)).toEqual([]);

    // The backups work, and only their restore test fails.
    const tested: BackupPlan = { ...plan, state: 'good', failing: false, keeps_old: 'restore_test' };
    act(() => root.unmount());
    root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() => root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={{ ...tab, plan: tested }} />));
    expect(text()).toContain('Until a restore test works, Sokmo deletes no old copies.');
    expect(text()).not.toContain('Until a new backup works');
});

it('turns on daily backups for one site with one press', () => {
    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    act(() => root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={tab} />));
    act(() => button('Turn on daily backups')!.click());
    expect(sent(put)).toEqual(['/backup-plans', { every: 'daily', keep_days: 14, storage: 'one', sites: ['site-1'] }]);

    act(() =>
        root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={{ ...tab, can_start: false }} />),
    );
    expect(button('Turn on daily backups')).toBeUndefined();
    expect(text()).toContain('Ask a deployer or admin');
});

it('says why a scheduled backup waits', () => {
    const waiting: Backup = { ...saved, status: 'queued', trigger: 'schedule', bytes: null, finished_at: null };
    const show = (more: Partial<Backup>) =>
        act(() => root.render(<BackupsIndex {...props} backups={[{ ...waiting, ...more }]} />));
    show({ deploy_stops: 1 });
    expect(text()).toContain('It runs again when the deploy is done.');
    show({ deploy_stops: 2 });
    expect(text()).toContain('It waits until the site had no deploy for 30 minutes.');
    show({ attempt: 2, start_after: '2026-12-22T01:10:00Z' });
    expect(text()).toContain('The first try failed.');
    openCopy();
    expect(text()).toContain('The schedule, second try');
});

const dates = Array.from({ length: 14 }, (_, day) => `2026-12-${10 + day}`);

it('answers whether every site is safe, and puts the ones with the same cause together', () => {
    const nights = { zone: 'UTC', dates, reasons: ['The disk is full.'] };
    const failed = {
        nights: 'ssssssssssssff',
        night_reasons: [
            [12, 0],
            [13, 0],
        ] as Array<[number, number]>,
    };
    const sites = [
        site(1, { ...daily, nights: 'uuussssssssstd' }),
        site(2, { ...daily, state: 'problem', ...failed }),
        site(3, { ...daily, state: 'problem', ...failed }),
        site(4, { ...daily, nights: 'sssssssssssssm' }),
    ];
    const show = (sites: BackupSite[]) =>
        act(() => root.render(<BackupsIndex {...props} view="sites" sites={sites} nights={nights} />));
    show(sites);
    // The newest night of site 1 is still to come, so the one before counts.
    expect(text()).toContain('1 of 4 sites have a copy from last night.');
    const causes = Array.from(document.querySelectorAll('[aria-label="What needs a look"] > li'));
    expect(causes.map((cause) => cause.textContent)).toEqual([
        '2 sites failed last nightThe disk is full.Show the sites',
        'Site 4 missed last nightOpen the site',
    ]);
    act(() => button('Show the sites')!.click());
    expect(dialog()!.textContent).toContain('Site 2');
    expect(dialog()!.textContent).not.toContain('Site 4');
    // One server is no table of servers.
    expect(document.querySelector('#server-nights-title')).toBeNull();
    show([sites[0], { ...sites[0], id: 'other' }]);
    expect(text()).toContain('All 2 sites have a copy from last night.');
});

it('does not call a site safe whose app uses another database', () => {
    const nights = { zone: 'UTC', dates, reasons: [] };
    const reason = 'The app uses another database. Sokmo backs up shop_12, not that one.';
    const other: Partial<BackupSite> = {
        ...daily,
        nights: 'ssssssssssssss',
        state: 'problem',
        other_database: true,
        reason,
    };
    const show = (sites: BackupSite[]) =>
        act(() => root.render(<BackupsIndex {...props} view="sites" sites={sites} nights={nights} />));
    show([site(1, other), site(2, { ...daily, nights: 'ssssssssssssss' })]);
    expect(text()).toContain('1 of 2 sites have a copy from last night.');
    expect(document.querySelector('[aria-label="What needs a look"]')!.textContent).toBe(
        'Site 1 uses a database that Sokmo does not back upOpen the site',
    );
    expect(document.querySelector('[aria-label="Sites"]')!.textContent).toContain(reason);
    show([site(1, other)]);
    expect(text()).toContain('Your site uses a database that has no backup.');

    act(() =>
        root.render(<BackupsPanel siteId="a" siteName="shop" ready backups={{ ...tab, other_database: reason }} />),
    );
    expect(text()).toContain(reason);
});

it('names the sites whose copy does not restore, also when last night was good', () => {
    const nights = { zone: 'UTC', dates, reasons: [] };
    const broken = { ...daily, nights: 'ssssssssssssss', test_failed: 'It needs postgis.' };
    const sites = [site(1, broken), site(2, broken), site(3, { ...daily, nights: 'ssssssssssssss' })];
    act(() => root.render(<BackupsIndex {...props} view="sites" sites={sites} nights={nights} />));
    expect(text()).toContain('All 3 sites have a copy from last night.');
    const causes = Array.from(document.querySelectorAll('[aria-label="What needs a look"] > li'));
    expect(causes.map((cause) => cause.textContent)).toEqual([
        '2 sites have a copy that does not restoreIt needs postgis.Show the sites',
    ]);
    act(() => button('Show the sites')!.click());
    expect(dialog()!.textContent).toContain('Site 2');
    expect(dialog()!.textContent).not.toContain('saved');
});

const passed = {
    at: '2026-12-22T03:00:00Z',
    backup_at: '2026-12-22T01:00:00Z',
    seconds: 48,
    tables: 12,
    rows: 3400,
};
const noTests: RestoreTests = {
    passed: null,
    last: null,
    running: null,
    next_at: null,
    weeks: [],
    overdue: false,
    refused: null,
};
const showTests = (tests: Partial<RestoreTests>, more: Partial<SiteBackups> = {}) => {
    const backups = { ...tab, rows: [saved], total: 1, last_good: saved, tests: { ...noTests, ...tests }, ...more };
    act(() => root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={backups} />));
    return document.querySelector('[aria-labelledby="restore-test-title"]');
};

it('says what the last restore test found, and mixes up no two ends of it', () => {
    expect(showTests({})!.textContent).toContain('No copy was tested yet.');
    const good = showTests({ passed })!;
    expect(good.textContent).toMatch(/12 tables and 3,400 rows in 48\ss\./);
    expect(good.querySelector('.text-danger-fg')).toBeNull();

    const ended = { at: passed.at, backup_at: passed.backup_at, reason: 'The reason.' };
    for (const [status, words] of [
        ['skipped', 'The last test was skipped'],
        ['not_run', 'The last test could not run'],
    ] as const) {
        const quiet = showTests({ passed, last: { ...ended, status } })!;
        expect(quiet.textContent).toContain(words);
        expect(quiet.textContent).toContain('The reason.');
        expect(quiet.querySelector('.text-danger-fg')).toBeNull();
    }
    const bad = showTests({ passed, last: { ...ended, status: 'failed' } })!;
    expect(bad.querySelector('.text-danger-fg')!.textContent).toContain('did not restore. The reason.');
    expect(bad.textContent).toContain('The last test that passed was');
    expect(document.querySelector('#safety-title')!.textContent).toMatch(/^A copy did not restore\. Last copy: /);
    expect(showTests({ passed, overdue: true })!.textContent).toContain('No copy was tested for more than 3 weeks.');
    // Without any copy there is nothing to test.
    expect(showTests({}, { rows: [], total: 0, last_good: null })).toBeNull();
});

it('marks the weeks, and says each of them to a screen reader', () => {
    const week = (from: string, state: 'passed' | 'skipped') => ({ from, state, at: null, reason: null });
    expect(showTests({ passed, weeks: [week('2026-12-21', 'passed')] })!.querySelector('ol')).toBeNull();
    const weeks = [week('2026-12-14', 'skipped'), week('2026-12-21', 'passed')];
    const marks = showTests({ passed, weeks })!.querySelectorAll('ol li .sr-only');
    expect(Array.from(marks, (mark) => mark.textContent)).toEqual([
        'Week of 14 Dec: skipped',
        'Week of 21 Dec: passed',
    ]);
});

it('offers no test that the server cannot make', () => {
    const refused = showTests({ refused: 'The backup comes from a newer MySQL.' })!;
    expect(refused.textContent).toContain('cannot be tested here. The backup comes from a newer MySQL.');
    expect(button('Test now')).toBeUndefined();
});

it('tests now, and stops a test that runs', () => {
    const visit = vi.spyOn(router, 'visit').mockImplementation(() => {});
    showTests({});
    act(() => button('Test now')!.click());
    expect(visit.mock.calls[0][0]).toBe('/sites/site-1/restore-tests');
    expect(visit.mock.calls[0][1]).toMatchObject({ method: 'post' });

    const running = {
        id: 'r1',
        waiting: false,
        step: 'read' as const,
        bytes: 1_000_000,
        backup_bytes: 5_000_000,
        note: null,
    };
    expect(showTests({ running })!.textContent).toMatch(/1\sMB of 5\sMB read/);
    expect(button('Test now')).toBeUndefined();
    act(() => button('Stop')!.click());
    expect(visit.mock.calls[1][0]).toBe('/restores/r1/run');
    expect(visit.mock.calls[1][1]).toMatchObject({ method: 'delete' });

    showTests({ running }, { can_start: false });
    expect(button('Stop')).toBeUndefined();
});

it('shows every server by its nights, the ones with trouble first, and leads to the sites', () => {
    const nights = { zone: 'UTC', dates, reasons: ['The disk is full.'] };
    const good = 'ssssssssssssss';
    const sites = [
        site(1, { ...daily, nights: good }),
        site(2, { ...daily, server_id: 'server-2', server: 'web-2', nights: good }),
        site(3, {
            ...daily,
            server_id: 'server-2',
            server: 'web-2',
            nights: 'sssssssssssssf',
            night_reasons: [[13, 0]],
        }),
    ];
    act(() => root.render(<BackupsIndex {...props} view="sites" sites={sites} nights={nights} />));
    const rows = Array.from(document.querySelectorAll('[role="slider"]'));
    expect(rows.map((row) => [row.getAttribute('aria-label'), row.getAttribute('aria-valuetext')])).toEqual([
        ['Backups of web-2', 'Wed 23 Dec, 1 failed of 2 sites'],
        ['Backups of web-1', 'Wed 23 Dec, its site saved'],
    ]);
    const several = [
        ...sites,
        site(4, { ...daily, server_id: 'server-2', server: 'web-2', nights: 'sssssssssssssm' }),
        ...[5, 6].map((number) => site(number, { ...daily, nights: good })),
    ];
    act(() => root.render(<BackupsIndex {...props} view="sites" sites={several} nights={nights} />));
    // One failed and one missed on the same server: the server counts two, as the card and the filters do.
    expect(document.querySelector('[role="slider"]')!.getAttribute('aria-valuetext')).toBe(
        'Wed 23 Dec, 1 failed, 1 missed of 3 sites',
    );
    expect(document.querySelector('[role="slider"]')!.textContent).toContain('2');
    expect(text()).toContain('4 of 6 sites have a copy from last night.');
    expect(button('Failed')!.textContent).toBe('Failed1');
    expect(button('Missed')!.textContent).toBe('Missed1');
    expect(button('Saved')!.textContent).toBe('Saved4');
    act(() => root.render(<BackupsIndex {...props} view="sites" sites={sites} nights={nights} />));
    act(() => {
        rows[0].dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    });
    expect(dialog()!.textContent).toContain('web-2, Wed 23 Dec');
    expect(Array.from(dialog()!.querySelectorAll('li')).map((item) => item.textContent)).toEqual([
        'Site 3The disk is full.failed',
        'Site 2saved',
    ]);
    inDialog('Night before');
    expect(dialog()!.textContent).toContain('all 2 sites saved');
});

const night = (day: number, state: BackupNight['state'], more: Partial<BackupNight> = {}): BackupNight => ({
    date: `2026-12-${day}`,
    state,
    at: `2026-12-${day}T01:00:00Z`,
    bytes: state === 'saved' ? 5_000_000 : null,
    seconds: state === 'saved' ? 120 : null,
    copies: state === 'saved' ? 1 : 0,
    failed: state === 'failed' ? 1 : 0,
    reason: null,
    backup_id: null,
    ...more,
});

it('says in one sentence whether a site is safe, and reads its nights with the keyboard', () => {
    const show = (more: Partial<SiteBackups>) =>
        act(() =>
            root.render(
                <BackupsPanel
                    siteId="site-1"
                    siteName="Shop"
                    ready
                    backups={{ ...tab, rows: [saved], last_good: saved, ...more }}
                />,
            ),
        );
    const good = [19, 20, 21].map((day) => night(day, 'saved'));
    show({ nights: [...good, night(22, 'saved', { backup_id: 'backup-1' })] });
    expect(document.querySelector('#safety-title')!.textContent).toMatch(/^Last copy: .*, 5\sMB\.$/);
    expect(text()).toContain('No copy was tested yet.');
    const strip = document.querySelector('[role="slider"]')!;
    const key = (key: string) =>
        act(() => {
            strip.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true }));
        });
    key('ArrowLeft');
    expect(strip.getAttribute('aria-valuetext')).toContain('Mon 21 Dec, saved');
    key('End');
    key('Enter');
    expect(dialog()!.textContent).toContain('Started by');

    show({ nights: [...good, night(22, 'failed', { reason: 'The disk is full.' }), night(23, 'missed')] });
    expect(document.querySelector('#safety-title')!.textContent).toContain('No copy for 2 nights.');
    const safety = () => document.querySelector('[aria-labelledby="safety-title"]')!.textContent;
    // The last night was missed, and the reason is the one of that night.
    expect(document.querySelector('#safety-title .text-attention-fg')).not.toBeNull();
    expect(safety()).toContain('The schedule was on, but no copy was made.');
    expect(safety()).toContain('Press Back up now to make one.');
    act(() => button('Table')!.click());
    expect(document.querySelector('table')!.textContent).toContain('The disk is full.');

    show({ nights: [...good, night(22, 'missed'), night(23, 'failed', { failed: 2, reason: 'The disk is full.' })] });
    expect(document.querySelector('#safety-title .text-danger-fg')).not.toBeNull();
    expect(safety()).toContain('2 tries. The disk is full.');
    show({ nights: [...good, night(22, 'missed')], can_start: false });
    expect(safety()).toContain('The copy of last night was missed.');
    expect(safety()).toContain('Ask a deployer or admin of this team to make one now.');

    // Under three nights there is no picture of nights, but the way of the copy.
    show({ nights: [night(22, 'unknown'), night(23, 'saved')] });
    expect(document.querySelector('[role="slider"]')).toBeNull();
    expect(document.querySelector('[aria-label="The way of this copy"]')).not.toBeNull();
});

it('says which server needs the agent, and offers no backup there', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    const needs_agent = { id: 'server-1', name: 'web-1', switching: false };
    const sites = [site(1, { needs_agent }), site(2)];
    act(() => root.render(<BackupsIndex {...props} view="sites" sites={sites} />));
    expect(text()).toContain('Backups need the Sokmo agent on web-1.');
    expect(text()).toContain('Site 2 has no schedule');
    expect(document.querySelector('[aria-label="Turn on the backups of Site 1"]')).toBeNull();
    act(() => button('Switch to the agent')!.click());
    expect(post.mock.calls[0][0]).toBe('/servers/server-1/agent');

    act(() => root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={{ ...tab, needs_agent }} />));
    expect(button('Back up now')).toMatchObject({ disabled: true, title: 'web-1 needs the Sokmo agent first' });
    expect(button('Turn on daily backups')).toBeUndefined();
});

it('changes the schedule of new sites on its own, and says what it needs and leaves out', () => {
    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    const sites = [site(1, { ...daily, bytes: 1_000_000 }), site(2, { ...daily, bytes: 2_000_000 })];
    const new_sites = { every: 'six_hours', keep_days: 7, storage: 'two' } as const;
    act(() => root.render(<BackupsIndex {...props} view="sites" sites={sites} new_sites={new_sites} />));
    expect(text()).toContain('New sites join by themselves: every 6 hours, kept for 7 days.');
    act(() => document.querySelector<HTMLElement>('[aria-label^="Change the backups of Site 1:"]')!.click());
    expect(text()).toMatch(/It needs about 30\sMB of storage/);
    expect(text()).toContain('Uploaded files and the .env file are not.');
    submit();
    expect(sent(put)![1]).not.toHaveProperty('new_sites');
    act(() => button('Cancel')!.click());
    act(() => document.querySelector<HTMLElement>('[aria-label="Change the backups of new sites"]')!.click());
    expect(radio('six_hours').checked).toBe(true);
    act(() => radio('off').click());
    submit();
    expect(sent(put, 1)![1]).toMatchObject({ every: 'off', sites: [], new_sites: false });
});

it('says where the app key is, and saves it with one press', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    const show = (change: Partial<SiteBackups>) =>
        act(() => root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={{ ...tab, ...change }} />));
    show({ app_key: 'server' });
    expect(text()).toContain('The app key is only on the server');
    act(() => button('Save it in Sokmo')!.click());
    expect(post.mock.calls[0][0]).toBe('/sites/site-1/app-key');

    show({ app_key: 'server', can_start: false });
    expect(text()).toContain('The app key is only on the server');
    expect(button('Save it in Sokmo')).toBeUndefined();

    show({ app_key: 'changing' });
    expect(text()).toContain('The server does not have the new app key yet');
    expect(text()).not.toContain('Sokmo has a copy');

    show({ app_key: 'saved' });
    expect(text()).not.toContain('only on the server');
    expect(text()).toContain('App key');

    show({ app_key: null });
    expect(text()).not.toContain('App key');
});
