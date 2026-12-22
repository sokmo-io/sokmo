// @vitest-environment happy-dom
import { http, router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi, type MockInstance } from 'vite-plus/test';

import BackupsIndex from '@/pages/Backups/Index';
import { BackupsPanel } from '@/pages/Sites/Backups';
import type { Backup, BackupPlan, BackupSite } from '@/types/models';
import type { BackupsIndexPageProps, SiteBackups } from '@/types/pages';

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
};
const key = { public_key: 'age1example', downloaded_at: '2026-12-01T00:00:00Z' };
const buckets = [
    { id: 'one', name: 'Offsite', bucket: 'acme-files', prefix: null },
    { id: 'two', name: 'Second', bucket: 'acme-more', prefix: 'shop' },
];
const props: BackupsIndexPageProps = {
    view: 'history',
    sites: [],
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
    last_good: null,
    backup_key: key,
    can_download_key: true,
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
const menuItems = () => Array.from(document.querySelectorAll<HTMLElement>('[role="menuitem"]'));
const openMenu = () => act(() => document.querySelector<HTMLElement>('[aria-label^="More actions"]')!.click());
const choose = (label: string) =>
    act(() =>
        menuItems()
            .find((item) => item.textContent?.startsWith(label))!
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

it('says that a backup is not tested, and gives the commands to restore it', () => {
    act(() => root.render(<BackupsIndex {...props} />));
    expect(text()).toContain('not tested');
    openMenu();
    expect(menuItems().map((item) => item.textContent)).toEqual([
        'DownloadThe encrypted file',
        'Restore by handThe commands to run',
        'Delete',
    ]);
    choose('Restore by hand');
    expect(text()).toContain('age --decrypt -i sokmo-backup-key.txt -o restore.dump shop.example.com-2026.dump.age');
    expect(text()).toContain('createdb -T template0 shop_example_com_restored');
    expect(text()).toContain('pg_restore --no-owner --no-privileges --exit-on-error -d shop_example_com_restored');
});

it('deletes the file, or only the entry', () => {
    const remove = vi.spyOn(router, 'delete').mockImplementation(() => {});
    act(() => root.render(<BackupsIndex {...props} />));
    openMenu();
    choose('Delete');
    act(() => button('Delete backup')!.click());
    expect(remove.mock.calls[0]).toMatchObject(['/backups/backup-1', { data: { keep_file: false } }]);
    act(() => document.querySelector<HTMLElement>('input[type="checkbox"], [role="checkbox"]')!.click());
    act(() => button('Remove from list')!.click());
    expect(remove.mock.calls[1]).toMatchObject(['/backups/backup-1', { data: { keep_file: true } }]);
});

it('offers people who only read nothing that changes a backup', () => {
    const running: Backup = { ...saved, id: 'backup-2', status: 'running', finished_at: null };
    act(() => root.render(<BackupsIndex {...props} backups={[running, saved]} can_stop={false} can_manage={false} />));
    expect(button('Stop')).toBeUndefined();
    openMenu();
    expect(menuItems()).toHaveLength(1);
});

it('starts one backup at a time, in the bucket that was chosen', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    act(() => root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={tab} />));
    act(() => button('Back up now')!.click());
    const select = document.querySelector('select')!;
    expect(text()).toContain('Bucket acme-files');
    act(() => {
        select.value = 'two';
        select.dispatchEvent(new Event('change', { bubbles: true }));
    });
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
    expect(text()).toContain('No database');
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
const daily: Partial<BackupSite> = { state: 'good', every: 'daily', keep_days: 30, storage: 'two' };
const names = () => Array.from(document.querySelectorAll('[role="rowheader"] a')).map((link) => link.textContent);
const radio = (value: string) => document.querySelector<HTMLInputElement>(`input[name="every"][value="${value}"]`)!;
const submit = () => act(() => document.querySelector('form')!.requestSubmit());
const sent = (put: MockInstance<typeof router.put>, call = 0) => put.mock.calls[call]?.slice(0, 2);

it('turns backups on for every site without a schedule, with a suggestion filled in', () => {
    const put = vi.spyOn(router, 'put').mockImplementation(() => {});
    const sites = [site(1, daily), site(2), site(3)];
    act(() => root.render(<BackupsIndex {...props} view="sites" sites={sites} without_database={2} />));
    expect(names()).toEqual(['Site 2', 'Site 3', 'Site 1']);
    expect(text()).toContain('2 sites have no backup schedule.');
    expect(text()).toContain('2 more sites without a database are not in this list.');
    expect(document.querySelector('input[type="search"]')).toBeNull();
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
        site(6, { ...daily, state: 'problem', reason: 'The disk is full.' }),
        site(7, { server: 'web-2' }),
    ];
    act(() => root.render(<BackupsIndex {...props} view="sites" sites={sites} />));
    expect(names()[0]).toBe('Site 6');
    expect(text()).toContain('The disk is full.');
    act(() => button('Backed up')!.click());
    expect(names()).toEqual(['Site 1', 'Site 2', 'Site 3', 'Site 4', 'Site 5']);
    act(() => button('Select')!.click());
    act(() => button('Select all 5')!.click());
    act(() => button('Set schedule…')!.click());
    expect(radio('daily').checked).toBe(true);
    expect(document.querySelector<HTMLSelectElement>('dialog select')!.value).toBe('30');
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
        keeps_old: true,
    };
    const open = (can_manage: boolean) => {
        act(() =>
            root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={{ ...tab, plan, can_manage }} />),
        );
        act(() => button('Change')!.click());
        return Array.from(document.querySelectorAll<HTMLOptionElement>('dialog select')[0].children)
            .filter((option) => (option as HTMLOptionElement).disabled)
            .map((option) => (option as HTMLOptionElement).value);
    };
    expect(open(false)).toEqual(['7', '14']);
    expect(text()).toContain('Only an admin can choose a shorter time');
    expect(text()).toContain('Until a new backup works, Sokmo deletes no old ones.');
    act(() => root.unmount());
    root = createRoot(document.body.appendChild(document.createElement('div')));
    expect(open(true)).toEqual([]);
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
    expect(text()).toContain('by the schedule');
});

it('answers whether everything is backed up, with the oldest first', () => {
    const summary = { sites: 3, fresh: 1, unplanned: 0, next_run_at: null, stored_bytes: 5_000_000 };
    const sites = [
        site(1, { ...daily, last_good_at: new Date().toISOString() }),
        site(2, { ...daily, last_good_at: new Date(Date.now() - 30 * 3_600_000).toISOString() }),
        site(3, { ...daily, state: 'problem' }),
    ];
    const show = (more: Partial<typeof summary>) =>
        act(() =>
            root.render(<BackupsIndex {...props} view="sites" sites={sites} summary={{ ...summary, ...more }} />),
        );
    show({});
    expect(text()).toContain('1 of 3 sites have a good backup from the last 24 hours.');
    expect(names()).toEqual(['Site 3', 'Site 2', 'Site 1']);
    show({ fresh: 3 });
    expect(text()).toContain('All 3 sites have a good backup from the last 24 hours.');
});

it('says which server needs the agent, and offers no backup there', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    const needs_agent = { id: 'server-1', name: 'web-1', switching: false };
    const sites = [site(1, { needs_agent }), site(2)];
    act(() => root.render(<BackupsIndex {...props} view="sites" sites={sites} />));
    expect(text()).toContain('Backups need the Sokmo agent on web-1.');
    expect(text()).toContain('Site 2 has no backup schedule.');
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
    act(() => document.querySelector<HTMLElement>('[aria-label="Change the backups of Site 1"]')!.click());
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
