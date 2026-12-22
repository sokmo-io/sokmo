// @vitest-environment happy-dom
import { http, router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi, type MockInstance } from 'vite-plus/test';

import BackupsIndex from '@/pages/Backups/Index';
import { BackupsPanel } from '@/pages/Sites/Backups';
import type { Backup } from '@/types/models';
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
    created_at: '2026-12-22T01:00:00Z',
    started_at: '2026-12-22T01:00:00Z',
    finished_at: '2026-12-22T01:02:00Z',
};
const key = { public_key: 'age1example', downloaded_at: '2026-12-01T00:00:00Z' };
const props: BackupsIndexPageProps = {
    backups: [saved],
    newer_page: null,
    older_page: null,
    backup_key: key,
    can_download_key: true,
    can_stop: true,
    can_manage: true,
};
const tab: SiteBackups = {
    rows: [],
    last_good: null,
    backup_key: key,
    can_download_key: true,
    storage: [
        { id: 'one', name: 'Offsite', bucket: 'acme-files', prefix: null },
        { id: 'two', name: 'Second', bucket: 'acme-more', prefix: 'shop' },
    ],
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
    act(() => root.render(<BackupsPanel siteId="site-1" ready backups={tab} />));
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
    act(() => root.render(<BackupsPanel siteId="site-1" ready backups={{ ...tab, rows: [waiting] }} />));
    expect(button('Back up now')!.disabled).toBe(true);
    expect(text()).toContain('A deploy or another backup on the same server goes first.');
});

it('does not offer a backup before there is a key and a bucket', () => {
    act(() => root.render(<BackupsPanel siteId="site-1" ready backups={{ ...tab, backup_key: null }} />));
    expect(button('Back up now')).toBeUndefined();
    act(() => root.render(<BackupsPanel siteId="site-1" ready backups={{ ...tab, storage: [] }} />));
    expect(button('Back up now')).toBeUndefined();
    expect(text()).toContain('Connect a bucket first');
    act(() => root.render(<BackupsPanel siteId="site-1" ready backups={null} />));
    expect(text()).toContain('No database');
});
