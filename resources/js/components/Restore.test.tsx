// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { BackupsPanel } from '@/pages/Sites/Backups';
import type { Backup, Restore } from '@/types/models';
import type { SiteBackups } from '@/types/pages';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => ({
        url: '/sites/site-1',
        flash: {},
        props: {
            auth: { user: { name: 'Ada' } },
            team: { id: 'a' },
            teams: [{ id: 'a', name: 'Team', role: 'owner' }],
        },
    }),
}));

const at = '2026-12-22T01:00:00Z';
const saved: Backup = {
    id: 'backup-1',
    site_id: 'site-1',
    site_name: 'Shop',
    domain: 'shop.example.com',
    database: 'shop',
    status: 'succeeded',
    error: null,
    actor: 'Ada',
    bytes: 5_000_000,
    postgres_version: 18,
    storage: 'Offsite',
    bucket: 'acme-files',
    object_key: 'shop.dump.age',
    file_name: 'shop.dump.age',
    trigger: 'manual',
    attempt: 1,
    deploy_stops: 0,
    start_after: null,
    created_at: at,
    started_at: at,
    finished_at: at,
    tested_at: null,
};
const ready: Restore = {
    id: 'restore-1',
    status: 'ready',
    actor: 'Ada',
    backup_id: 'backup-1',
    backup_at: at,
    backup_bytes: 5_000_000,
    database: 'shop',
    restored_name: 'shop_restored_20261223_040506',
    kept_name: null,
    log: [{ at, tone: 'good', text: '12 tables and 3,400 rows are in.' }],
    bytes: 5_000_000,
    tables: 12,
    rows: 3400,
    restored_bytes: 9_000_000,
    live_tables: 13,
    live_bytes: 9_500_000,
    error: null,
    waiting: false,
    deploys_since: 2,
    created_at: at,
    switched_at: null,
    finished_at: null,
};
const live: Restore = { ...ready, status: 'live', kept_name: 'shop_before_20261223_050607', switched_at: at };

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.spyOn(router, 'reload').mockImplementation(() => {});
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

function show(restore: Restore | null, more: Partial<SiteBackups> = {}) {
    const rows = more.rows ?? [saved];
    const backups: SiteBackups = {
        plan: null,
        needs_agent: null,
        rows,
        total: rows.length,
        restore,
        last_good: saved,
        backup_key: { public_key: 'age1example', downloaded_at: at },
        can_download_key: true,
        storage: [{ id: 'one', name: 'Offsite', bucket: 'acme-files', prefix: null }],
        can_start: true,
        can_manage: true,
        ...more,
    };
    act(() => root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={backups} />));
}
const text = () => document.body.textContent ?? '';
// A button that can load also holds the words it shows then, such as "RestoreStarting…".
const buttons = (label: string) =>
    Array.from(document.querySelectorAll('button')).filter((item) => {
        const words = item.textContent?.trim() ?? '';
        return words.startsWith(label) && /^([A-Z].*…)?$/.test(words.slice(label.length));
    });
const inDialog = (label: string) => buttons(label).find((item) => item.closest('dialog[open]'))!;

it('restores the newest backup from its row, after saying that the site keeps its database', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    show(null, { rows: [saved, { ...saved, id: 'backup-2', tested_at: at }] });
    expect(buttons('Restore').filter((item) => !item.closest('dialog'))).toHaveLength(1);
    act(() => buttons('Restore')[0].click());
    expect(text()).toContain('The site keeps its own until you switch.');
    act(() => inDialog('Restore').click());
    expect(post.mock.calls[0][0]).toBe('/backups/backup-1/restore');
});

it('compares both databases, and switches only with the name of the site', () => {
    show(ready);
    const tiles = Array.from(document.querySelectorAll('[aria-label="Databases"] li')).map((tile) => tile.textContent);
    expect(tiles[0]).toContain('the site uses this');
    expect(tiles[1]).toContain('shop_restored_20261223_040506');
    expect(tiles[1]).toContain('3,400 rows');
    expect(buttons('Restore')[0].disabled).toBe(true);

    act(() => buttons('Switch the site')[0].click());
    expect(text()).toContain('will be missing from the site');
    expect(text()).toContain('deployed 2 times since then');
    expect(inDialog('Switch the site').disabled).toBe(true);
});

it('goes back with one press, and warns before the old database goes', () => {
    const remove = vi.spyOn(router, 'delete').mockImplementation(() => {});
    show(live);
    const tiles = Array.from(document.querySelectorAll('[aria-label="Databases"] li')).map((tile) => tile.textContent);
    expect(tiles[0]).toContain('shop_before_20261223_050607');
    expect(tiles[1]).toContain('the site uses this');
    act(() => buttons('Go back')[0].click());
    expect(remove.mock.calls[0][0]).toBe('/restores/restore-1/switch');

    act(() => buttons('Remove the old one')[0].click());
    expect(text()).toContain('After this you can’t go back');
    act(() => inDialog('Remove database').click());
    expect(remove.mock.calls[1][0]).toBe('/restores/restore-1');
});

it('says why a restore ended, and shows the others only what they may do', () => {
    show({ ...ready, status: 'failed', tables: null, error: 'The backup file is damaged.' });
    expect(text()).toContain('The site was not touched');
    expect(text()).toContain('The backup file is damaged.');
    expect(buttons('Try again')).toHaveLength(1);

    show(ready, { can_manage: false });
    expect(text()).toContain('Only an owner or admin can go on with it.');
    expect(buttons('Switch the site').filter((item) => !item.closest('dialog'))).toHaveLength(0);
    expect(buttons('Restore')).toHaveLength(0);
});

it('shows ten of many backups first', () => {
    show(null, { rows: Array.from({ length: 60 }, (_, id) => ({ ...saved, id: String(id) })), total: 360 });
    const rows = () => document.querySelectorAll('[aria-label="Backup of shop.example.com"]').length;
    expect(rows()).toBe(10);
    expect(text()).toContain('These are the newest 60 of 360.');
    act(() => buttons('Show 50 more backups')[0].click());
    expect(rows()).toBe(60);
});
