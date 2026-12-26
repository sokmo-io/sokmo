// @vitest-environment happy-dom
import { HttpResponseError } from '@inertiajs/core';
import { http, router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi, type MockInstance } from 'vite-plus/test';

import BackupsIndex from '@/pages/Backups/Index';
import { BackupsPanel } from '@/pages/Sites/Backups';
import { guideHref } from '@/lib/guides';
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
    first: false,
    sent: false,
    attempt: 1,
    first_try: null,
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
    last_good: null,
    backup_key: key,
    can_download_key: true,
    code: 'acme/shop',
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
const guide = () => document.querySelector('a[href^="https://sokmo.io/docs/"]')?.getAttribute('href');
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
    const request = vi.spyOn(http.getClient(), 'request').mockResolvedValue({
        status: 200,
        headers: {},
        data: '{"name":"key.txt","content":"THE SECRET","receipt":"mark"}',
    });
    const save = vi.spyOn(URL, 'createObjectURL').mockReturnValue('blob:key');
    act(() => root.render(<BackupsIndex {...props} backups={[]} backup_key={null} />));
    expect(text()).toContain('Save your backup key first');
    await act(async () => button('Download the key')!.click());
    expect(request.mock.calls[0][0]).toMatchObject({ method: 'post', url: '/backups/key' });
    expect(await (save.mock.calls[0][0] as Blob).text()).toBe('THE SECRET');
    expect(request.mock.calls[1][0]).toMatchObject({ method: 'put', url: '/backups/key', data: { receipt: 'mark' } });
    expect(save.mock.invocationCallOrder[0]).toBeLessThan(request.mock.invocationCallOrder[1]);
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
    // One command: when the name is taken, nothing is read into the database that has it.
    expect(text()).toContain(
        'createdb -T template0 -E UTF8 shop_example_com_restored && pg_restore --no-owner --no-privileges --exit-on-error -d shop_example_com_restored restore.dump',
    );
    expect(dialog()!.textContent).toContain('Nothing you have is changed.');
    expect(dialog()!.textContent).toContain(
        'If there is a database with this name already, the command stops and changes nothing. Write another name in both places',
    );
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
    // The file drops tables before it makes them, so it is never read into a database that was there.
    expect(text()).toContain(
        "mysql -e 'CREATE DATABASE `shop_example_com_restored` CHARACTER SET utf8mb4' && gunzip -c restore.sql.gz | mysql --binary-mode shop_example_com_restored",
    );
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
    const some = { ...tab, rows: [saved], last_good: saved };
    act(() => root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={some} />));
    act(() => button('Back up now')!.click());
    expect(text()).toContain('Bucket acme-files');
    pick('Storage connection', tab.storage[1].name);
    expect(text()).toContain('Bucket acme-more, folder shop');
    act(() => document.querySelector('form')!.requestSubmit());
    expect(post.mock.calls[0]?.slice(0, 2)).toEqual(['/sites/site-1/backups', { storage: 'two' }]);

    const waiting: Backup = { ...saved, id: 'backup-2', status: 'queued', bytes: null, finished_at: null };
    act(() =>
        root.render(
            <BackupsPanel siteId="site-1" siteName="Shop" ready backups={{ ...some, rows: [waiting, saved] }} />,
        ),
    );
    expect(button('Back up now')!.disabled).toBe(true);
    expect(text()).toContain('A deploy or another backup on the same server goes first.');
});

it('asks nothing when there is one place to send a copy to', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    const one = { ...tab, rows: [saved], last_good: saved, storage: tab.storage.slice(0, 1) };
    act(() => root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={one} />));
    act(() => button('Back up now')!.click());
    expect(dialog()).toBeNull();
    expect(post.mock.calls[0]?.slice(0, 2)).toEqual(['/sites/site-1/backups', { storage: 'one' }]);
});

const planOn: BackupPlan = {
    every: 'daily',
    keep_days: 14,
    storage: 'one',
    storage_name: 'Offsite',
    time_zone: 'Asia/Kuala_Lumpur',
    next_run_at: '2026-12-25T18:00:00Z',
    turned_on_by: 'Ada',
    state: 'pending',
    failing: false,
    keeps_old: null,
};
const steps = () =>
    Array.from(document.querySelectorAll('ol[aria-label="The steps of the first copy"] li')).map((step) =>
        step.textContent!.replace(/\s/g, ' '),
    );
const showTab = (more: Partial<SiteBackups>) =>
    act(() =>
        root.render(
            <BackupsPanel
                siteId="site-1"
                siteName="Shop"
                domain="shop.example.com"
                serverName="web-1"
                ready
                backups={{ ...tab, ...more }}
            />,
        ),
    );

it('has one card with one next step while there is no copy, in the place of a notice for each thing', () => {
    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    const needs_agent = { id: 'server-1', name: 'web-1', switching: false };
    const missing = { storage: [], backup_key: null, needs_agent, app_key: 'server' } as const;
    const card = () => document.querySelector('[aria-labelledby="no-copies-title"]')!;
    const primary = () => Array.from(card().querySelectorAll('a, button')).map((item) => item.textContent);

    showTab({ ...missing, storage: [] });
    expect(card().textContent).toContain('No copies yet');
    expect(card().textContent).toContain('If this server is lost today, its data is lost with it.');
    expect(primary()).toEqual(['Open Storage']);
    // Nothing else shouts beside it, and nothing is red.
    expect(document.querySelector('[role="status"]')).toBeNull();
    expect(document.querySelector('.text-danger-fg')).toBeNull();

    showTab({ ...missing, storage: tab.storage });
    expect(card().textContent).toContain('web-1 needs one change first');
    showTab({ ...missing, storage: tab.storage, needs_agent: null });
    expect(primary()).toEqual(['Download the keyPreparing']);
    showTab({});
    expect(card().textContent).toContain('makes the first copy at once');
    act(() => button('Turn on daily backups')!.click());
    expect(put.mock.calls[0]?.slice(0, 2)).toEqual([
        '/backup-plans',
        { sites: ['site-1'], every: 'daily', keep_days: 14, storage: 'one' },
    ]);
    showTab({ can_start: false, can_manage: false });
    expect(primary()).toEqual([]);
    expect(card().textContent).toContain('Ask a deployer or admin of this team');
});

it('shows each step of the first copy while it happens', () => {
    const first: Backup = { ...saved, first: true, trigger: 'schedule', finished_at: null };
    const plan = planOn;
    const tests = tab.tests;
    showTab({ plan, rows: [{ ...first, status: 'queued', bytes: null, started_at: null }] });
    expect(text()).toContain('shop.example.com keeps running. You can close this page');
    expect(steps().map((step) => step.includes('to come'))).toEqual([true, true, true, true]);
    showTab({ plan, rows: [{ ...first, status: 'running', bytes: 2_000_000 }], disk: null });
    expect(steps()[0]).toContain('Reading the database, working on it');
    expect(steps()[1]).toContain('2 MB so far');

    const sent: Backup = { ...first, status: 'succeeded', sent: true };
    const test = { id: 'test-1', waiting: false, step: 'read', bytes: 40, backup_bytes: 100, note: null } as const;
    const now = (running: SiteBackups['tests']['running']) =>
        showTab({ plan, rows: [sent], last_good: sent, tests: { ...tests, running } });
    now({ ...test, waiting: true });
    expect(steps()[1]).toContain('Packed, locked and sent, done');
    expect(text()).toContain('Sokmo opens it as soon as the server is free.');
    now(test);
    expect(steps()[2]).toContain('Opening the copy, working on it');
    expect(document.querySelector('[role="progressbar"]')!.getAttribute('aria-valuenow')).toBe('40');
    now({ ...test, step: 'count' });
    expect(steps()[3]).toContain('Counting every table, working on it');
    expect(text()).not.toContain('Your database is safe');

    // And it ends with the answer, and with what the copy does not hold.
    const done: Backup = { ...sent, tested_at: '2026-12-25T04:00:00Z', tested_tables: 34, tested_rows: 81_204 };
    const passed = { at: '2026-12-25T04:00:00Z', backup_at: sent.created_at, seconds: 9, tables: 34, rows: 81_204 };
    showTab({ plan: { ...plan, state: 'good' }, rows: [done], last_good: done, tests: { ...tests, passed } });
    expect(document.querySelector('#safety-title')!.textContent).toBe('Your database is safe');
    const parts = document.querySelector('[aria-labelledby="in-the-copy-title"]')!.textContent;
    expect(parts).toContain('34 tables with 81,204 rowsIn the copy');
    expect(parts).toContain('Uploaded filesPictures and documentsNot in it');
    expect(parts).toContain('.envPasswords and keys of the appNot in it');
    expect(parts).toContain('acme/shopOn GitHub');
});

it('says that the database is on another server', () => {
    const disk = { server: 'db-1', total: 9, free: 5, read_at: saved.created_at, old: false };
    showTab({ plan: planOn, disk, rows: [{ ...saved, first: true, status: 'running' }] });
    expect(text()).toContain('The database is on db-1: the copy is made there.');
});

it('says what went wrong with the first copy, and lets a person try again at once', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    const failed: Backup = {
        ...saved,
        first: true,
        status: 'failed',
        error: 'The bucket refused the key.',
        stopped_at: 'bucket',
    };
    const retry: Backup = {
        ...saved,
        id: 'retry',
        first: true,
        status: 'queued',
        attempt: 2,
        start_after: '2026-12-25T18:00:00Z',
        first_try: { error: failed.error, stopped_at: 'bucket' },
    };
    const own: Backup = { ...failed, id: 'own', first: false, error: 'Could not find it.', stopped_at: 'server' };
    showTab({ plan: planOn, rows: [retry, own, failed], storage: tab.storage.slice(0, 1) });
    const card = document.querySelector('[aria-labelledby="first-failed-title"]')!;
    expect(card.textContent).toContain('The bucket refused the key.');
    expect(card.textContent).not.toContain('Could not find it.');
    expect(card.textContent).toContain('Your site and its database are untouched, but there is no copy yet.');
    expect(card.textContent).toContain('Test the connection in Storage');
    expect(card.textContent).toContain('Sokmo tries again by itself');
    act(() => button('Try again')!.click());
    expect(post.mock.calls[0]?.slice(0, 2)).toEqual(['/sites/site-1/backups', { storage: 'one' }]);
    showTab({ plan: planOn, rows: [failed], can_start: false });
    expect(button('Try again')).toBeUndefined();
});

it('never calls a copy safe that nobody opened, and says that MySQL comes back by hand', () => {
    const mysql: Backup = { ...saved, program: 'mysql', restore_off: 'Sokmo cannot restore a backup of MySQL yet.' };
    const skipped = { status: 'skipped', at: saved.created_at, backup_at: saved.created_at } as const;
    const reason = 'The disk of the server has no room for it.';
    showTab({ plan: planOn, rows: [mysql], last_good: mysql, tests: { ...tab.tests, last: { ...skipped, reason } } });
    expect(document.querySelector('#safety-title')!.textContent).toBe('Copied, not opened yet');
    expect(text()).toContain(reason);
    const passed = { at: saved.created_at, backup_at: saved.created_at, seconds: 9, tables: 3, rows: 5 };
    showTab({ plan: planOn, rows: [mysql], last_good: mysql, tests: { ...tab.tests, passed } });
    expect(document.querySelector('#safety-title')!.textContent).toBe('Your database is safe');
    expect(text()).toContain('you restore it by hand for now');
    act(() => button('See how')!.click());
    expect(dialog()!.textContent).toContain('Restore by hand');
});

it('does not offer a backup before there is a key and a bucket', () => {
    act(() =>
        root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={{ ...tab, backup_key: null }} />),
    );
    expect(button('Back up now')).toBeUndefined();
    expect(text()).toContain('First save your backup key');
    act(() => root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={{ ...tab, storage: [] }} />));
    expect(button('Back up now')).toBeUndefined();
    expect(text()).toContain('First connect a bucket');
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
    const some = { ...tab, rows: [saved], last_good: saved };
    const open = (can_manage: boolean) => {
        act(() =>
            root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={{ ...some, plan, can_manage }} />),
        );
        act(() => button('Change')!.click());
        return choices('Keep each backup for', 'disabled');
    };
    expect(open(false)).toEqual(['7 days', '14 days']);
    expect(text()).toContain('Only an admin can choose a shorter time');
    expect(text()).toContain('Until a new copy works, Sokmo deletes no old ones.');
    act(() => root.unmount());
    root = createRoot(document.body.appendChild(document.createElement('div')));
    expect(open(true)).toEqual([]);

    // The backups work, and only their restore test fails.
    const tested: BackupPlan = { ...plan, state: 'good', failing: false, keeps_old: 'restore_test' };
    act(() => root.unmount());
    root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() => root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={{ ...some, plan: tested }} />));
    expect(text()).toContain('Until a restore test works, Sokmo deletes no old copies.');
    expect(text()).not.toContain('Until a new copy works');
});

it('says that old copies stay while the schedule brings none, also beside a good copy from elsewhere', () => {
    const plan: BackupPlan = {
        every: 'daily',
        keep_days: 14,
        storage: 'one',
        storage_name: 'Offsite',
        time_zone: 'UTC',
        next_run_at: '2026-12-23T18:00:00Z',
        turned_on_by: 'Ada',
        state: 'good',
        failing: false,
        keeps_old: 'backup',
    };
    showTab({ rows: [saved], last_good: saved, plan });
    expect(text()).toContain('Until a new copy reaches Offsite, Sokmo deletes no old ones.');
    showTab({ rows: [saved], last_good: saved, plan: { ...plan, keeps_old: null } });
    expect(text()).not.toContain('deletes no old');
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
    failed: null,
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

    const ended = { at: passed.at, backup_at: passed.backup_at, of_last_good: true, reason: 'The reason.' };
    for (const [status, words] of [
        ['skipped', 'The last test was skipped'],
        ['not_run', 'The last test could not run'],
    ] as const) {
        const quiet = showTests({ passed, last: { ...ended, status } })!;
        expect(quiet.textContent).toContain(words);
        expect(quiet.textContent).toContain('The reason.');
        expect(quiet.querySelector('.text-danger-fg')).toBeNull();
    }
    const failed = { ...ended, status: 'failed' } as const;
    const bad = showTests({ passed, last: failed, failed })!;
    expect(bad.textContent!.match(/The reason\./g)).toHaveLength(1);
    expect(bad.querySelector('.text-danger-fg')!.textContent).toContain('did not restore. The reason.');
    expect(bad.textContent).toContain('The last test that passed was');
    expect(document.querySelector('#safety-title')!.textContent).toBe('The copy does not open');
    expect(text()).toContain('Do not rely on it yet.');
    const facts = document.querySelector('[aria-label="What makes a copy safe"]')!.textContent;
    expect(facts).toContain('Does not open');
    expect(facts).not.toContain('Opened and counted');
    const parts = () => document.querySelector('[aria-labelledby="in-the-copy-title"]')!.textContent;
    expect(parts()).toContain('DatabaseNot countedDoes not open');
    showTests({});
    expect(parts()).toContain('DatabaseNot counted yetIn the copy');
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
    expect(document.querySelector('#safety-title')!.textContent).toBe('Copied, not opened yet');
    expect(document.querySelector('[aria-label="What makes a copy safe"]')!.textContent).toMatch(/acme-files, 5\sMB/);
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
    expect(document.querySelector('#safety-title')!.textContent).toBe('No copy for 2 nights');
    const safety = () => document.querySelector('[aria-labelledby="safety-title"]')!.textContent;
    // The last night was missed, and the reason is the one of that night.
    expect(document.querySelector('[aria-labelledby="safety-title"] .text-attention-fg')).not.toBeNull();
    expect(safety()).toContain('The schedule was on, but no copy was made.');
    expect(button('Back up now')!.disabled).toBe(false);
    act(() => button('Table')!.click());
    expect(document.querySelector('table')!.textContent).toContain('The disk is full.');

    show({ nights: [...good, night(22, 'missed'), night(23, 'failed', { failed: 2, reason: 'The disk is full.' })] });
    expect(document.querySelector('[aria-labelledby="safety-title"] .text-danger-fg')).not.toBeNull();
    expect(safety()).toContain('2 tries. The disk is full.');
    show({ nights: [...good, night(22, 'missed')], can_start: false });
    expect(safety()).toContain('The copy of last night was missed');
    expect(safety()).toContain('Ask a deployer or admin of this team to make one now.');

    // Under three nights there is no picture of nights.
    show({ nights: [night(22, 'unknown'), night(23, 'saved')] });
    expect(document.querySelector('[role="slider"]')).toBeNull();
});

it('says which server needs the agent, and offers no backup there', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    const needs_agent = { id: 'server-1', name: 'web-1', switching: false };
    const sites = [site(1, { needs_agent }), site(2), site(3, { last_good_at: '2026-12-22T01:00:00Z' })];
    act(() => root.render(<BackupsIndex {...props} view="sites" sites={sites} />));
    expect(text()).toContain('Backups need the Sokmo agent on web-1.');
    expect(text()).toContain('2 sites have no schedule');
    expect(document.querySelector('[aria-label="Turn on the backups of Site 1"]')).toBeNull();
    act(() => button('Switch to the agent')!.click());
    expect(post.mock.calls[0][0]).toBe('/servers/server-1/agent');

    act(() => root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={{ ...tab, needs_agent }} />));
    expect(button('Back up now')).toBeUndefined();
    expect(button('Turn on daily backups')).toBeUndefined();
    expect(button('Switch to the agent')).toBeDefined();
    const some = { ...tab, needs_agent, rows: [saved], last_good: saved };
    act(() => root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={some} />));
    expect(button('Back up now')).toMatchObject({ disabled: true, title: 'web-1 needs the Sokmo agent first' });
});

it('starts a team with one card, and shows the first copies by server while they are made', () => {
    act(() => root.render(<BackupsIndex {...props} view="sites" sites={[site(1), site(2)]} backup_key={null} />));
    expect(document.querySelector('[aria-labelledby="no-copies-title"]')!.textContent).toContain('2 sites');
    expect(button('Download the key')).toBeDefined();
    expect(text()).not.toContain('None of 2 sites');
    act(() => root.render(<BackupsIndex {...props} view="sites" sites={[site(1), site(2)]} />));
    expect(button('Turn on for all 2')).toBeDefined();

    const first_since = '2026-12-25T01:00:00Z';
    const first_on = { id: 'db', name: 'db-1', provider: 'hetzner' };
    const on = { every: 'daily', keep_days: 14, nights: 'uuur', first_since, first_on } as const;
    const good = { last_good_at: '2026-12-25T01:02:00Z', nights: 'uuus' };
    const sites = [
        site(1, { ...on, ...good, first: 'opened' }),
        site(2, { ...on, first: 'copying', active: 'running' }),
        site(3, { ...on, first: 'waiting', active: 'queued' }),
    ];
    act(() => root.render(<BackupsIndex {...props} view="sites" sites={sites} />));
    const card = document.querySelector('[aria-labelledby="first-copies-title"]')!.textContent;
    expect(card).toContain('1 of 3 copies made and opened');
    expect(card).toContain('db-11 of 3 done');
    expect(card).toContain('site-2.example.comcopying, 1 waits');
    expect(card).toContain('One site at a time on each server');
    expect(text()).not.toContain('last night');

    // One that failed did so today: there was no night yet.
    const broken = site(5, { ...on, nights: 'uuuf', first: 'failed', reason: 'The disk is full.' });
    act(() => root.render(<BackupsIndex {...props} view="sites" sites={[...sites, broken]} />));
    expect(text()).toContain('Failed');
    expect(text()).not.toContain('last night');

    // A site without a schedule is not on its way: the page still says so.
    act(() => root.render(<BackupsIndex {...props} view="sites" sites={[...sites, site(4)]} />));
    expect(document.querySelector('[aria-labelledby="first-copies-title"]')).not.toBeNull();
    expect(text()).toContain('Site 4 has no schedule');

    const done = sites.map((one) => ({ ...one, ...good, active: null, first: 'opened' as const }));
    act(() => root.render(<BackupsIndex {...props} view="sites" sites={done} />));
    expect(document.querySelector('[aria-labelledby="first-copies-title"]')).toBeNull();
    expect(text()).toContain('All 3 sites have a copy.');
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
        act(() =>
            root.render(
                <BackupsPanel
                    siteId="site-1"
                    siteName="Shop"
                    ready
                    backups={{ ...tab, rows: [saved], last_good: saved, ...change }}
                />,
            ),
        );
    show({ app_key: 'server' });
    expect(text()).toContain('The app key is only on the server');
    act(() => button('Save it in Sokmo')!.click());
    expect(post.mock.calls[0][0]).toBe('/sites/site-1/app-key');

    show({ app_key: 'server', can_start: false });
    expect(text()).toContain('The app key is only on the server');
    expect(button('Save it in Sokmo')).toBeUndefined();

    show({ app_key: 'changing' });
    expect(text()).toContain('The server may not have the newest app keys yet');
    // The file can have the old key too, so the page does not say that it is lost.
    expect(text()).not.toMatch(/only the new one|nobody can read/);
    expect(text()).toContain('Keep the old ones too');
    expect(text()).not.toContain('Sokmo has a copy');

    show({ app_key: 'saved' });
    expect(text()).not.toContain('only on the server');
    expect(text()).toContain('App key');

    show({ app_key: null });
    expect(text()).not.toContain('App key');
});

it('gives the owner the app key as a file, without showing it', async () => {
    const request = vi.spyOn(http.getClient(), 'request').mockResolvedValue({
        status: 200,
        headers: {},
        data: '{"name":"shop.example.com-app-key.txt","content":"APP_KEY=THE SECRET"}',
    });
    const save = vi.spyOn(URL, 'createObjectURL').mockReturnValue('blob:key');
    showTab({ app_key: 'saved' });
    await act(async () => button('Download app key')!.click());
    expect(request.mock.calls.map(([call]) => [call.method, call.url])).toEqual([
        ['post', '/sites/site-1/app-key/file'],
    ]);
    expect(await (save.mock.calls[0][0] as Blob).text()).toBe('APP_KEY=THE SECRET');
    expect(document.documentElement.outerHTML).not.toContain('THE SECRET');
    expect(reload).not.toHaveBeenCalled();
});

it('offers the app key only to the owner, and only when Sokmo has it', () => {
    for (const app_key of ['saved', 'kept', 'changing', 'waiting'] as const) {
        showTab({ app_key });
        expect(button('Download app key'), app_key).toBeDefined();
        showTab({ app_key, can_download_key: false });
        expect(button('Download app key'), app_key).toBeUndefined();
        expect(text(), app_key).toContain('App key');
    }
    for (const app_key of ['server', 'unclear', null] as const) {
        showTab({ app_key });
        expect(button('Download app key'), String(app_key)).toBeUndefined();
    }
});

it('says which app key Sokmo has when the server had or may have another one', () => {
    showTab({ app_key: 'saved' });
    expect(text()).not.toMatch(/key (that )?the server|old key/);
    showTab({ app_key: 'kept' });
    expect(text()).toContain(
        'Sokmo and the file have the key that was on the server, not the other one that was saved here',
    );
    showTab({ app_key: 'changing' });
    expect(text()).toContain('Sokmo and the file have the newest keys. The server may still have the old ones');
    expect(text()).not.toContain('App key saved');
    showTab({ app_key: 'changing', can_download_key: false });
    expect(text()).toContain('Sokmo has the newest keys. The server may still have the old ones');
    showTab({ app_key: 'waiting' });
    expect(text()).toContain(
        'Sokmo and the file have the newest keys. Until the app restarts, it may still use the old ones',
    );
    expect(text()).not.toContain('App key saved');
});

it('leads to the environment when Sokmo cannot tell which app key counts', () => {
    showTab({ app_key: 'unclear' });
    expect(text()).toContain('APP_KEY points to another value in .env, or is there twice with different values');
    expect(text()).not.toContain('App key saved');
    const link = [...document.querySelectorAll('a')].find((one) => one.textContent === 'Open the environment');
    expect(link!.getAttribute('href')).toBe('/sites/site-1/environment');
    showTab({ app_key: 'unclear', can_download_key: false });
    expect(text()).toContain('APP_KEY points to another value in .env');
    expect(text()).not.toContain('Open the environment');
});

it('says why there is no file with the app key', async () => {
    vi.spyOn(http.getClient(), 'request').mockRejectedValue(
        new HttpResponseError('No', {
            status: 422,
            headers: {},
            data: '{"message":"Sokmo does not have the app key."}',
        }),
    );
    const save = vi.spyOn(URL, 'createObjectURL');
    showTab({ app_key: 'saved' });
    await act(async () => button('Download app key')!.click());
    expect(text()).toContain('Sokmo does not have the app key.');
    expect(save).not.toHaveBeenCalled();
});

it('says only that the key was downloaded, because nobody can see whether the file was kept', () => {
    const facts = () => document.querySelector('[aria-label="What makes a copy safe"]')!.textContent;
    showTests({ passed });
    expect(facts()).toMatch(/Key downloaded.*\d/);
    expect(text()).not.toMatch(/backup key (is |was |not )?saved/i);
    showTests({ passed }, { backup_key: null });
    expect(facts()).toContain('Key not downloaded');
    expect(document.querySelector('#safety-title')!.textContent).toBe('Almost safe: download your backup key');
});

it('makes one copy without a schedule, such as before a big change', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    showTab({ storage: tab.storage.slice(0, 1) });
    const card = document.querySelector('[aria-labelledby="no-copies-title"]')!;
    const labels = Array.from(card.querySelectorAll('button'), (item) => item.textContent);
    expect(labels.map((label) => label!.replace(/(Starting|Turning on)$/, ''))).toEqual([
        'Back up now',
        'Choose',
        'Turn on daily backups',
    ]);
    act(() => button('Back up now')!.click());
    expect(post.mock.calls[0]?.slice(0, 2)).toEqual(['/sites/site-1/backups', { storage: 'one' }]);
});

it('keeps saying that a copy did not open when a later test could not run', () => {
    const ended = { at: passed.at, backup_at: passed.backup_at, of_last_good: true };
    const failed = { ...ended, status: 'failed', reason: 'The reason.' } as const;
    const later = { ...ended, status: 'not_run', reason: 'The server did not answer.' } as const;
    const open = showTests({ passed, last: later, failed })!;
    expect(open.querySelector('.text-danger-fg')!.textContent).toContain('did not restore. The reason.');
    expect(open.textContent).toContain('The server did not answer.');
    expect(document.querySelector('#safety-title')!.textContent).toBe('The copy does not open');
});

const didNotOpen = {
    at: passed.at,
    backup_at: passed.backup_at,
    status: 'failed',
    reason: 'The reason.',
} as const;

it('does not say of a newer copy that it does not open', () => {
    const failed = { ...didNotOpen, of_last_good: false };
    showTests({ last: failed, failed });
    const parts = document.querySelector('[aria-labelledby="in-the-copy-title"]')!.textContent;
    expect(parts).toContain('DatabaseNot counted yetIn the copy');
    expect(document.querySelector('[aria-label="What makes a copy safe"]')!.textContent).toContain(
        'The last test failed',
    );
    const words = () => document.querySelector('#safety-title')!.parentElement!.textContent;
    expect(words()).toMatch(/^The last copy that was tested does not open/);
    expect(words()).toContain('did not restore, and nobody opened the newest one yet.');

    showTests({ last: failed, failed, next_at: '2026-12-31T04:09:00Z' }, { plan: planOn });
    expect(words()).toMatch(/Sokmo opens the newest copy (?!again).*31 Dec/);

    // What did not open can be deleted by now, and the one that is left did open.
    showTests({ last: failed, failed }, { last_good: { ...saved, tested_at: passed.at } });
    expect(words()).not.toContain('nobody opened the newest one yet');
});

it('says which copy a person restored after the newest one did not open', () => {
    const failed = { ...didNotOpen, backup_at: '2026-12-22T02:00:00Z', of_last_good: true };
    const later = { ...passed, at: '2026-12-22T05:00:00Z' };
    const card = showTests({ passed: later, failed })!;
    expect(card.textContent).toMatch(/The copy from .* was restored and checked .*12 tables/);
    expect(card.textContent).not.toContain('The last test that passed was');
    expect(document.querySelector('#safety-title')!.textContent).toBe('The copy does not open');
});

it('says that the restore test is what comes again, and not the copy', () => {
    const failed = { ...didNotOpen, of_last_good: true };
    const words = () => document.querySelector('#safety-title')!.parentElement!.textContent;
    showTests({ last: failed, failed, next_at: '2026-12-31T04:09:00Z' }, { plan: planOn });
    expect(words()).toMatch(/Sokmo opens the newest copy again .*31 Dec/);
    expect(words()).not.toContain('tries again');
    showTests({ last: failed, failed }, { plan: planOn });
    expect(words()).toContain('Sokmo opens the next copy by itself.');
});

it('offers a schedule also after a copy without one failed', () => {
    const failed: Backup = { ...saved, status: 'failed', error: 'The bucket did not answer.', first: false };
    const show = (more: Partial<SiteBackups>) => showTab({ rows: [failed], total: 1, last_good: null, ...more });
    show({});
    expect(document.querySelector('#first-failed-title')).not.toBeNull();
    expect(button('Try again')).toBeDefined();
    expect(document.querySelector('#site-plan-title')).not.toBeNull();
    expect(button('Choose')).toBeDefined();
    expect(button('Turn on daily backups')).toBeDefined();
    show({ plan: planOn });
    expect(document.querySelector('#site-plan-title')).toBeNull();
});

it('names the copy that did not open before a night without one', () => {
    const failed = { ...didNotOpen, of_last_good: true };
    const title = () => document.querySelector('#safety-title')!.textContent;
    const words = () => document.querySelector('#safety-title')!.parentElement!.textContent;
    const good = [19, 20, 21].map((day) => night(day, 'saved'));
    showTests({ last: failed, failed }, { nights: [...good, night(22, 'missed')] });
    expect(title()).toBe('The copy does not open');
    expect(words()).toContain('The copy of last night was missed too, so perhaps no copy works.');
    expect(document.querySelector('[aria-labelledby="safety-title"] .text-danger-fg')).not.toBeNull();

    showTests(
        { last: failed, failed },
        { nights: [...good, night(22, 'missed'), night(23, 'failed', { reason: 'The disk is full.' })] },
    );
    expect(title()).toBe('The copy does not open');
    expect(words()).toContain('There is no copy for 2 nights either, so perhaps no copy works. The disk is full.');

    // An older one opened, so there is one that works.
    showTests(
        { passed, last: failed, failed },
        { nights: [...good, night(22, 'failed', { reason: 'The disk is full.' })], can_start: false },
    );
    expect(words()).toContain('The copy of last night failed too. The disk is full.');
    expect(words()).not.toContain('perhaps no copy works');
    expect(words()).toContain('Ask a deployer or admin of this team to make one now.');
    showTests({ passed }, { nights: [...good, night(22, 'missed')] });
    expect(title()).toBe('The copy of last night was missed');
});

it('counts only what is in the copy that it shows', () => {
    const parts = () => document.querySelector('[aria-labelledby="in-the-copy-title"]')!.textContent;
    showTests({ passed });
    expect(parts()).toContain('DatabaseThis copy was not countedIn the copy');
    showTests({ passed }, { last_good: { ...saved, tested_at: passed.at, tested_tables: 14, tested_rows: 23_400 } });
    expect(parts()).toContain('14 tables with 23,400 rows');
});

it.each(['sites', 'history'] as const)('shows how to set up backups only to who may do it: %s', (view) => {
    const show = (can_plan: boolean) =>
        act(() => root.render(<BackupsIndex {...props} view={view} backups={[]} can_plan={can_plan} />));
    show(true);
    expect(guide()).toBe(guideHref('backups'));
    show(false);
    expect(guide()).toBeUndefined();
});
