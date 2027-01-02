// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { BackupsPanel } from '@/pages/Sites/Backups';
import type { Backup, BackupDisk, Restore } from '@/types/models';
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
    program: 'postgresql',
    release: null,
    unsteady: [],
    restore_off: null,
    storage: 'Offsite',
    bucket: 'acme-files',
    object_key: 'shop.dump.age',
    file_name: 'shop.dump.age',
    trigger: 'manual',
    first: false,
    sent: false,
    attempt: 1,
    first_try: null,
    deploy_stops: 0,
    start_after: null,
    created_at: at,
    started_at: at,
    finished_at: at,
    tested_at: null,
    tested_tables: null,
    tested_rows: null,
    stopped_at: null,
    room_needed: 2_000_000_000,
    silent_server: null,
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
    deploys: ['2026-12-22T09:00:00Z', '2026-12-22T15:00:00Z'],
    unsure: false,
    deploy_again: false,
    has_redis: false,
    can_preview: false,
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

function show(restore: Restore | null, more: Partial<SiteBackups> = {}, unknownRestore = false) {
    const rows = more.rows ?? [saved];
    const backups: SiteBackups = {
        plan: null,
        needs_agent: null,
        rows,
        total: rows.length,
        nights: [],
        tests: {
            unknown_restore: unknownRestore,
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
        restore,
        last_good: saved,
        backup_key: { public_key: 'age1example', downloaded_at: at },
        can_download_key: true,
        code: 'acme/shop',
        app_key: 'saved',
        storage: [
            { id: 'one', name: 'Offsite', endpoint: 'https://s3.example.com', bucket: 'acme-files', prefix: null },
        ],
        can_start: true,
        can_manage: true,
        ...more,
    };
    act(() => root.render(<BackupsPanel siteId="site-1" siteName="Shop" ready backups={backups} />));
}
const text = () => document.body.textContent ?? '';
// A button that can load also holds the words it shows then, such as "RestoreStarting".
const buttons = (label: string) =>
    Array.from(document.querySelectorAll('button')).filter((item) => {
        const words = item.textContent?.trim() ?? '';
        return words.startsWith(label) && /^([A-Z].*)?$/.test(words.slice(label.length));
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

const disk: BackupDisk = { server: 'web-1', total: 80e9, free: 30e9, read_at: at, old: false };

it('draws the room on the disk before the press, and nothing from an old reading', () => {
    const open = (disk: BackupDisk | null) => {
        show(null, { disk });
        act(() => buttons('Restore')[0].click());
        return document.querySelector('dialog[open]')!;
    };
    expect(open(disk).querySelector('figure')!.textContent).toMatch(
        /Used 50\sGBFree now 30\sGBRoom it needs, with a reserve about 2\sGB$/,
    );
    expect(inDialog('Restore')).toBeDefined();

    const tight = open({ ...disk, free: 1e9 });
    expect(tight.querySelector('figure')!.textContent).toMatch(
        /end of the disk.*Free now 1\sGB.*about 2\sGBMissing 1\sGB$/,
    );
    expect(tight.querySelector('[role="alert"]')!.textContent).toContain('There is not enough room');
    expect(inDialog('Try anyway')).toBeDefined();

    const old = open({ ...disk, old: true });
    expect(old.querySelector('figure')).toBeNull();
    expect(old.textContent).toContain('The last disk reading of web-1 is too old');
});

const boxes = (root: ParentNode = document) =>
    Array.from(root.querySelectorAll('[role="group"] li')).map((box) => box.textContent);

it('compares both databases, and switches only with the name of the site', () => {
    show(ready);
    const [own, restored] = boxes();
    expect(own).toContain('The site uses this');
    expect(restored).toContain('shop_restored_20261223_040506');
    expect(restored).toContain('(UTC)');
    expect(own).not.toContain('(UTC)');
    expect(buttons('Restore')[0].disabled).toBe(true);

    act(() => buttons('Switch the site')[0].click());
    const dialog = document.querySelector('dialog[open]')!;
    expect(dialog.textContent).toMatch(
        /of data will be missing from the site\. It stays in the old database, so you can go back\./,
    );
    expect(dialog.textContent).toMatch(/in the backup.*not in it/);
    expect(dialog.textContent).toContain('takes the name of the current one');
    expect(dialog.textContent).toContain('2 deploys since then');
    expect(boxes(dialog)[0]).toContain('The site uses this');
    expect(boxes(dialog)[1]).toContain('After the switch');
    expect(dialog.querySelector('input')).toBeNull();

    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    act(() => inDialog('Switch the site').click());
    expect(post.mock.calls[0][0]).toBe('/restores/restore-1/switch');
    act(() => post.mock.calls[0][2]?.onStart?.({} as never));
    act(() => inDialog('Switch the site').click());
    expect(post).toHaveBeenCalledTimes(1);
});

it('links to personal logins and copies just the restored database name before switching', async () => {
    const write = vi.spyOn(navigator.clipboard, 'writeText').mockResolvedValue();
    show({ ...ready, can_preview: true });
    const card = document.querySelector('[aria-labelledby="restore-title"]')!;
    expect(card.textContent).toContain('personal login from Database');
    expect(card.querySelector('a')?.getAttribute('href')).toBe('/sites/site-1/database');
    expect(card.textContent?.split(ready.restored_name)).toHaveLength(2);
    const copy = card.querySelector<HTMLButtonElement>('button[aria-label="Copy restored database name"]')!;
    await act(async () => copy.click());
    expect(write).toHaveBeenCalledWith(ready.restored_name);
});

it('leaves out the login instructions and copy button when the restored database is closed', () => {
    for (const restore of [ready, live, { ...ready, without_previous: true }]) {
        show(restore);
        const card = document.querySelector('[aria-labelledby="restore-title"]')!;
        expect(card.textContent).not.toContain('personal login');
        expect(card.querySelector('a[href="/sites/site-1/database"]')).toBeNull();
        expect(card.querySelector('button[aria-label="Copy restored database name"]')).toBeNull();
    }
});

it('says which jobs run again and warns about Redis only when the site has it', () => {
    const dialog = (has_redis: boolean) => {
        show({ ...ready, has_redis, deploys: [] });
        act(() => buttons('Switch the site')[0].click());
        const words = document.querySelector('dialog[open]')!.textContent;
        expect(words).toContain('Jobs that waited in the database at backup time can run again.');
        act(() => inDialog('Cancel').click());
        return words;
    };
    expect(dialog(false)).not.toContain('Redis');
    expect(dialog(true)).toContain(
        'The restore leaves Redis unchanged. Its cache can hold old answers and its queue can hold jobs for data that is gone.',
    );
});

it('shows what is lost before it goes back, and how much space a removal gives', () => {
    const remove = vi.spyOn(router, 'delete').mockImplementation(() => {});
    show(live, { disk });
    const [old, restored] = boxes();
    expect(old).toContain('shop_before_20261223_050607');
    expect(restored).toContain('The site uses this');
    act(() => buttons('Go back to the old data')[0].click());
    expect(document.querySelector('dialog[open]')!.textContent).toContain('It stays in the restored database.');
    expect(remove).not.toHaveBeenCalled();
    act(() => inDialog('Go back to the old data').click());
    expect(remove.mock.calls[0][0]).toBe('/restores/restore-1/switch');
    act(() => inDialog('Cancel').click());

    act(() => buttons('Remove the old one')[0].click());
    expect(text()).toContain('After this you can’t go back');
    expect(document.querySelector('dialog[open] figure')!.textContent).toMatch(/Comes back 9\.5\sMB/);
    act(() => inDialog('Remove database').click());
    expect(remove.mock.calls[1][0]).toBe('/restores/restore-1');
    expect(remove.mock.calls[1][1]!.data).toEqual({ database: 'shop_before_20261223_050607' });
});

it('marks the deploys since the switch before it goes back, and says that their migrations run again', () => {
    const again = 'Deploy the site again after that, so its migrations run.';
    const dialog = (deploys: string[]) => {
        show({ ...live, switched_at: '2026-12-22T12:00:00Z', deploys });
        act(() => buttons('Go back to the old data')[0].click());
        const words = document.querySelector('dialog[open]')!.textContent;
        act(() => inDialog('Cancel').click());
        return words;
    };
    const both = dialog(['2026-12-22T09:00:00Z', '2026-12-22T15:00:00Z']);
    expect(both).toContain('1 deploy since then');
    expect(both).toContain(again);
    const before = dialog(['2026-12-22T09:00:00Z']);
    expect(before).not.toContain('since then');
    expect(before).not.toContain(again);
});

it('asks for a deploy after switching, even after the old database is gone', () => {
    const reminder = 'Deploy the site again to run the missing migrations.';
    for (const restore of [live, null, ready]) {
        show(restore, { deploy_again: true });
        expect(text()).toContain(reminder);
        expect(text()).not.toContain('only in the restored database');
        expect(text()).not.toContain('uses its own database again');
    }
    show(live, { deploy_again: false });
    expect(text()).not.toContain(reminder);
});

it('asks for a deploy after going back, until the site had one', () => {
    show({ ...ready, deploy_again: true });
    expect(text()).toContain('Deploy the site again, so they run here too.');
    expect(text()).not.toContain('Nothing has changed for the site.');
    show(ready);
    expect(text()).toContain('Nothing has changed for the site.');
    expect(text()).not.toContain('Deploy the site again, so they run here too.');
});

it('asks for that deploy once, also when the copy is gone or a newer restore stands there', () => {
    const times = () => text().split('Deploy the site again').length - 1;
    show(null, { deploy_again: true });
    expect(times()).toBe(1);
    show(ready, { deploy_again: true });
    expect(times()).toBe(1);
    show({ ...ready, deploy_again: true }, { deploy_again: true });
    expect(times()).toBe(1);
    show(live, { deploy_again: false });
    expect(times()).toBe(0);
});

it('says what a restore that was cut off left on the server', () => {
    const left = (reason: 'old_agent' | 'unproven') => ({ name: `sokmo_restore_${reason}`, server: 'db-1', reason });
    show(null, { leftovers: [] });
    expect(text()).not.toContain('temporary database');
    show(null, { leftovers: [left('old_agent')] });
    expect(text()).toContain('may have left a temporary database');
    expect(text()).toContain('sokmo_restore_old_agent');
    expect(text()).toContain('Update sokmo-agent on db-1 to 0.17.0 or later');
    show(null, { leftovers: [left('old_agent'), left('unproven')] });
    expect(text()).toContain('may have left 2 temporary databases');
    expect(text()).toContain('Nothing on db-1 proves that they came from this site');
});

it('removes only the database that the dialog showed when it opened', () => {
    const remove = vi.spyOn(router, 'delete').mockImplementation(() => {});
    show(ready);
    act(() => buttons('Remove')[0].click());
    const dialog = () => document.querySelector('dialog[open]')!;
    const name = 'shop_restored_20261223_040506';
    expect(boxes(dialog())[1]).toContain(name);
    act(() => inDialog('Remove database').click());
    expect(remove.mock.calls[0][1]!.data).toEqual({ database: name });

    // Somebody else switches meanwhile. The dialog says so, and its picture stays.
    show(live);
    expect(dialog().textContent).toContain('Remove the restored database?');
    expect(boxes(dialog())[1]).toContain(name);
    expect(dialog().textContent).toContain('This restore has moved on.');
    expect(inDialog('Remove database').disabled).toBe(true);

    // What opens next shows the state of now.
    act(() => inDialog('Cancel').click());
    act(() => buttons('Remove the old one')[0].click());
    expect(dialog().textContent).toContain('Remove the old database?');
    expect(inDialog('Remove database').disabled).toBe(false);
});

it('says what the copy holds, and leads to an older one when there is one', () => {
    const older: Backup = { ...saved, id: 'backup-0', created_at: '2026-12-21T01:00:00Z' };
    const ask = (rows: Backup[]) => {
        show(null, { rows });
        act(() => buttons('Restore')[0].click());
        return document.querySelector('dialog[open]')!;
    };
    expect(ask([saved]).textContent).toContain('It holds the data up to');
    expect(text()).not.toContain('Lost it earlier?');
    expect(ask([saved, { ...older, status: 'failed' }]).textContent).not.toContain('Lost it earlier?');

    expect(ask([saved, older]).textContent).toContain('Lost it earlier?');
    act(() => inDialog('Choose an older copy').click());
    expect(document.querySelector('dialog[open]')).toBeNull();
    expect(document.activeElement!.id).toBe('site-backups-title');
});

it('says whether every table is there, before the site moves', () => {
    show({ ...ready, live_tables: 12 });
    expect(text()).toContain('All 12 tables are there.');
    expect(document.querySelector('[role="alert"]')).toBeNull();
    show(ready);
    const warning = () => document.querySelector('[role="alert"]')!.textContent;
    expect(warning()).toContain('It has 12 tables, but the site’s own database has 13.');
    expect(warning()).toContain('There were 2 deploys since the backup');
    show({ ...ready, deploys: [] });
    expect(warning()).toContain('Find out why before you switch.');
    show({ ...ready, live_tables: null });
    expect(text()).toContain('It has 12 tables.');
    expect(document.querySelector('[role="alert"]')).toBeNull();
});

it('marks no database as the one in use while nobody knows which it is', () => {
    const error = 'web-1 has lost its record of this job, so Sokmo does not know which database the site uses.';
    const kept_name = 'shop_before_20261223_050607';
    for (const status of ['switching', 'returning'] as const) {
        const switched_at = status === 'returning' ? at : null;
        show({ ...ready, status, kept_name, switched_at, error, unsure: true });
        expect(boxes()).toHaveLength(2);
        expect(text()).not.toContain('The site uses this');
        expect(text()).not.toContain('for a few seconds');
        expect(text()).toContain('Not known');
        expect(text()).toContain('no new deploy');
        expect(text()).toContain('Check PostgreSQL');
        expect(text()).not.toContain('Switching');
        expect(document.querySelector('[role="group"] li')!.className).not.toContain('success');
        expect(document.querySelector('[role="group"]')!.getAttribute('aria-label')).toBe(
            'Sokmo does not know which of the two databases Shop uses.',
        );
        expect(text()).toContain(error);
    }
    show({ ...ready, status: 'switching', kept_name });
    expect(boxes()[0]).toContain('The site uses this');
});

it('does not say that a restore goes on, or is whole, when nobody knows it', () => {
    show({ ...ready, status: 'restoring', tables: null, rows: null, unsure: true, error: 'Nobody knows.' });
    expect(text()).not.toContain('The server fills a new database');
    expect(document.querySelector('[role="progressbar"]')).toBeNull();
    expect(text()).not.toContain('(running)');
    expect(boxes()[0]).toContain('The site uses this');
    expect(buttons('Stop')).toHaveLength(1);

    show({ ...ready, tables: null, rows: null, unsure: true });
    expect(text()).toContain('Sokmo does not know whether the restored database is whole');
    expect(text()).not.toContain('The backup is restored');
    expect(buttons('Switch the site').filter((item) => !item.closest('dialog'))).toHaveLength(0);
    expect(buttons('Remove').filter((item) => !item.closest('dialog'))).toHaveLength(1);
});

it('shows the steps of a restore with the time each took', () => {
    const second = (seconds: number) => new Date(Date.parse(at) + seconds * 1000).toISOString();
    const log: Restore['log'] = [
        { at, tone: 'step', text: 'Opening the backup', step: 'check' },
        { at: second(9), tone: 'step', text: 'Reading the data', step: 'read' },
    ];
    show({ ...ready, status: 'restoring', tables: null, rows: null, bytes: 2_500_000, log });
    expect(document.querySelector('[role="progressbar"]')!.getAttribute('aria-valuenow')).toBe('50');
    expect(text()).toMatch(
        /Open the backup, look for room \(done\)9\.0\ss.*Read the data \(running\)2\.5\sMB of 5\sMB/,
    );
    expect(boxes()[0]).toContain('The site uses this');

    log.push({ at: second(20), tone: 'bad', text: 'The file is damaged.' });
    show({ ...ready, status: 'failed', tables: null, error: 'The file is damaged.', log });
    expect(document.querySelector('[role="progressbar"]')).toBeNull();
    expect(boxes()).toEqual([]);
    expect(text()).toContain('Read the data');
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

it('shows five of many backups first', () => {
    show(null, { rows: Array.from({ length: 60 }, (_, id) => ({ ...saved, id: String(id) })), total: 360 });
    const rows = () => document.querySelectorAll('[aria-label="Backup of shop.example.com"]').length;
    expect(rows()).toBe(5);
    expect(text()).toContain('These are the newest 60 of 360.');
    act(() => buttons('Show 55 more copies')[0].click());
    expect(rows()).toBe(60);
});

it('keeps restore and test starts closed while this version cannot read an unfinished restore', () => {
    const failed = { ...ready, status: 'failed', finished_at: at } as const;
    const title = 'Update Sokmo before starting another restore or test.';
    show(failed, {}, true);
    expect(text()).toContain('This version of Sokmo cannot read an unfinished restore.');
    expect(buttons('Back up now')[0].disabled).toBe(false);
    expect(text()).not.toContain('Press Test now');
    for (const label of ['Restore', 'Test now', 'Try again']) {
        expect(buttons(label)[0]).toMatchObject({ disabled: true, title });
    }
    act(() => document.querySelector<HTMLButtonElement>('li[aria-label="Backup of shop.example.com"] button')!.click());
    expect(inDialog('Restore')).toMatchObject({ disabled: true, title });
    show(failed);
    expect(buttons('Try again')[0].disabled).toBe(false);
    expect(buttons('Restore')[0].disabled).toBe(false);
    expect(buttons('Test now')[0].disabled).toBe(false);
});

it('links a silent program to the database server and a missing database to the steps by hand', () => {
    const failed: Restore = { ...ready, status: 'failed', log: [], finished_at: at };
    const error = 'PostgreSQL did not answer on db-1. Check the server page, then try again.';
    show({ ...failed, error, help: { server: 'db-1' } });
    const card = () => document.querySelector('[aria-labelledby="restore-title"]')!;
    expect(card().textContent).toContain(error);
    expect(card().querySelector('a')?.getAttribute('href')).toBe('/servers/db-1');
    const missing = 'The database of this site is not on the server any more. Put the backup back by hand.';
    show({ ...failed, error: missing, help: 'by_hand' });
    expect(card().textContent).toContain(missing);
    expect(card().querySelector('a')?.getAttribute('href')).toBe('https://sokmo.io/docs/backups/#restore-by-hand');
});

it('asks before restoring the failed backup into a new database', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    const failed: Restore = {
        ...ready,
        status: 'failed',
        backup_id: 'older',
        finished_at: at,
        can_recover: true,
        error: 'The database is missing. Restore the backup into a new database.',
    };
    const action = 'Restore into a new database';
    show(failed, { can_manage: false });
    expect(buttons(action)).toHaveLength(0);
    show(failed, {}, true);
    expect(buttons(action)[0]?.disabled).toBe(true);
    show(failed);
    act(() => buttons(action)[0].click());
    expect(document.querySelectorAll('dialog[open]')).toHaveLength(1);
    const dialog = document.querySelector('dialog[open]')!;
    expect(dialog.textContent).toContain('The site will use the new database only after you switch.');
    expect(dialog.textContent).not.toContain('keeps its own');
    expect(post).not.toHaveBeenCalled();
    act(() => inDialog(action).click());
    expect(post).toHaveBeenCalledWith('/backups/older/restore', { recover: ready.id }, expect.anything());
});

it('warns before a switch without an old database and finishes without offering to go back', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    const copy = { ...ready, without_previous: true, live_bytes: null, live_tables: null };
    show(copy);
    expect(text()).not.toMatch(/Its data of today|uses its own|beside the site/);
    act(() => buttons('Switch the site')[0].click());
    const dialog = document.querySelector('dialog[open]')!;
    expect(dialog.textContent).toContain('is not in this backup. There is no way back after this switch.');
    expect(dialog.textContent).not.toContain('The old database is gone');
    expect(dialog.textContent).not.toMatch(/you can go back|Its data of today|current one/);
    expect(dialog.textContent).toContain('2 deploys since then');
    act(() => inDialog('Switch the site').click());
    expect(post.mock.calls[0][0]).toBe('/restores/restore-1/switch');
    act(() => inDialog('Cancel').click());
    show({ ...copy, status: 'live', switched_at: at, finished_at: at });
    expect(text()).toContain('The site uses the restored database.');
    expect(text()).not.toMatch(/Go back|go back|Remove the old|remove the old|Its data until/);
    expect(document.querySelector('[aria-labelledby="restore-title"] details')!.nextElementSibling).toBeNull();
    expect(buttons('Restore')[0].disabled).toBe(false);
});

it('does not draw a live database while a recovery waits or when the copy is discarded', () => {
    const copy = { ...ready, without_previous: true, live_bytes: null, live_tables: null };
    for (const status of ['restoring', 'switching'] as const) {
        show({ ...copy, status });
        expect(text()).not.toMatch(/uses its own|keeps using|change places|Its data of today/);
    }
    show(copy);
    act(() => buttons('Remove')[0].click());
    const dialog = document.querySelector('dialog[open]')!;
    expect(dialog.textContent).toContain('Remove the restored database?');
    expect(dialog.textContent).not.toContain('Its data of today');
});

it('offers the existing agent update instructions on the database server before recovery', () => {
    const failed: Restore = {
        ...ready,
        status: 'failed',
        finished_at: at,
        can_recover: false,
        update_agent: {
            name: 'db-1',
            ip: '192.0.2.5',
            port: 2222,
            updates: {
                state: 'behind',
                sources: [],
                waiting: [],
                agent_held: true,
                old_files: [],
                skipped: 0,
                agent_needed: '0.22.0',
                reloads_started: false,
            },
        },
        error: 'The database is missing. Update sokmo-agent on db-1 to 0.22.0 or later first.',
    };
    show(failed);
    expect(buttons('Restore into a new database')).toHaveLength(0);
    act(() => buttons('Update the agent')[0].click());
    const dialog = document.querySelector('dialog[open]')!;
    expect(dialog.textContent).toContain('Update sokmo-agent on db-1');
    expect(dialog.textContent).toContain('sokmo-agent is on hold');
    expect(dialog.textContent).toContain('sudo apt-mark unhold sokmo-agent');
    expect(dialog.textContent).toContain('ssh root@192.0.2.5 -p 2222');
    expect(dialog.textContent).toContain('--only-upgrade');
});
