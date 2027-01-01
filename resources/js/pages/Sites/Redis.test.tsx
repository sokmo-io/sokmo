// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { siteDetail } from '@/lib/siteTesting';
import type { RedisChange, RedisNow, SiteRedis } from '@/types/redis';

import { RedisPanel } from './Redis';

const router = vi.hoisted(() => ({ post: vi.fn(), put: vi.fn(), delete: vi.fn(), reload: vi.fn() }));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    router,
    usePage: () => ({ url: '/sites/shop/redis', props: {} }),
}));

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    Object.values(router).forEach((one) => one.mockReset());
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

const MIB = 1024 * 1024;
const site = siteDetail({
    server_name: 'fra-app-1',
    server_ip: '203.0.113.10',
    runtime: 'php',
    database_kind: 'mysql',
});
const line = (key: string, now: string | null, value: string | null, why: 'your_value' | null = null) => ({
    key,
    now,
    hidden: false,
    new: value,
    new_hidden: false,
    why,
});
const none: SiteRedis = {
    redis: null,
    connected: false,
    places: { cache: false, queue: false, sessions: false },
    settings: {
        connection: [line('REDIS_HOST', '127.0.0.1', '/run/shop-redis/redis.sock')],
        cache: [line('CACHE_STORE', 'database', 'redis')],
        queue: [line('QUEUE_CONNECTION', 'database', 'redis')],
        sessions: [line('SESSION_DRIVER', 'database', 'redis')],
    },
    wrote: [],
    unfit: null,
    agent: null,
    room: { memory: 3891, most: 1024, others: 0 },
    choices: [64, 128, 256],
    suggested: 128,
    highest: 1024,
    least: 16,
    ran: true,
    horizon: false,
    unwatched: null,
    queue_elsewhere: false,
    queue_blocked: null,
    shares_user_with: [],
    socket: '/run/shop-redis/redis.sock',
};
const works: SiteRedis = {
    ...none,
    redis: { id: 7, limit_mb: 128, version: '8.1.1', unsure: false },
    connected: true,
    places: { cache: true, queue: false, sessions: false },
    settings: { ...none.settings, connection: [], cache: [line('CACHE_STORE', 'redis', 'database')] },
};
const now = (more: Partial<RedisNow> = {}, used = 62, jobs = 0): RedisNow => ({
    status: { running: true, version: '8.1.1', used_bytes: used * MIB, limit_bytes: 128 * MIB, jobs },
    waiting: { state: 'none' },
    ...more,
});
const change = (more: Partial<RedisChange>): RedisChange => ({
    id: 1,
    kind: 'add',
    limit_mb: 128,
    places: works.places,
    step: 'server',
    state: 'running',
    actor: 'Alex',
    error: null,
    note: null,
    note_about: null,
    created_at: new Date().toISOString(),
    finished_at: null,
    ...more,
});
const show = (page: SiteRedis, more: Partial<Parameters<typeof RedisPanel>[0]> = {}) =>
    act(() => root.render(<RedisPanel page={page} now={now()} site={site} canManage {...more} />));
const text = () => (document.body.textContent ?? '').replaceAll('\u00A0', ' ');
const buttons = (name: string) =>
    [...document.querySelectorAll('button')].filter((one) =>
        (one.getAttribute('aria-label') ?? one.textContent ?? '').startsWith(name),
    );
const press = (name: string, at = 0) => act(() => buttons(name).at(at)!.click());

it('adds Redis with one press, and moves only the cache', () => {
    show(none);
    expect(text()).toContain('Your site works without Redis.');
    // The database of the site by its true name.
    expect(text()).toContain('MySQL');
    expect(text()).not.toContain('PostgreSQL');
    press('Add Redis');
    expect(router.post).toHaveBeenCalledWith(
        '/sites/shop/redis',
        { limit_mb: 128, cache: true, replaces: [] },
        expect.anything(),
    );
});

it('asks before it replaces a setting of a person', () => {
    const page = {
        ...none,
        settings: { ...none.settings, cache: [line('CACHE_STORE', 'file', 'redis', 'your_value')] },
    };
    show(page);
    press('Add Redis');
    expect(router.post).not.toHaveBeenCalled();
    expect(document.querySelector('dialog[open]')!.textContent).toContain('CACHE_STORE');
    press('Replace and add Redis');
    expect(router.post.mock.calls[0][1]).toMatchObject({ replaces: ['CACHE_STORE'] });
});

it('moves the queue only when nothing waits', () => {
    show(works, { now: now({ waiting: { state: 'some', jobs: 18 } }) });
    expect(text()).toContain('18 jobs in MySQL are not done yet. Move the queue once they are.');
    expect(buttons('Move to Redis')).toHaveLength(0);
    show(works);
    press('Move to Redis');
    expect(text()).toContain('Sokmo counts the jobs once more before the change.');
    expect(router.put).not.toHaveBeenCalled();
    press('Move to Redis', -1);
    expect(router.put).toHaveBeenCalledWith(
        '/sites/shop/redis/places',
        { redis: 7, queue: true, replaces: [] },
        expect.anything(),
    );
});

it('says who does the jobs of an app with Horizon', () => {
    const horizon = 'The usual workers do the jobs, and look only at the queue default.';
    show({ ...works, horizon: true });
    expect(text()).not.toContain(horizon);
    press('Move to Redis');
    expect(text()).toContain(`${horizon} In Settings you can name more, or choose Horizon.`);
    show({ ...works, horizon: true, places: { ...works.places, queue: true } });
    expect(text()).toContain(horizon);
});

it('keeps the queue and Redis while Horizon does the jobs', () => {
    const queue = () => document.querySelector<HTMLButtonElement>('button[aria-label^="Queue"]')!;
    const page = { ...works, horizon: true, places: { ...works.places, queue: true } };
    show(page);
    expect(queue().disabled).toBe(false);
    expect((buttons('Remove Redis')[0] as HTMLButtonElement).disabled).toBe(false);
    show(page, { site: { ...site, horizon: true } });
    expect(queue().disabled).toBe(true);
    expect((buttons('Remove Redis')[0] as HTMLButtonElement).disabled).toBe(true);
    expect(text()).toContain('Horizon does the jobs, and it needs them in Redis.');
    expect(text()).toContain('Choose the usual workers in Settings first.');
});

it('says that the data goes before the last press, and never removes jobs', () => {
    show(works, { now: now({}, 62, 3) });
    expect((buttons('Remove Redis')[0] as HTMLButtonElement).disabled).toBe(true);
    expect(text()).toContain('Wait for all 3 jobs to finish before removing Redis.');
    show(works);
    press('Remove Redis');
    const dialog = document.querySelector('dialog[open]')!.textContent;
    expect(dialog).toContain('Anything your app stored in Redis is deleted for good.');
    expect(dialog).toContain('Redis isn’t in backups.');
    expect(router.delete).not.toHaveBeenCalled();
    press('Remove Redis', -1);
    expect(router.delete).toHaveBeenCalledWith(
        '/sites/shop/redis',
        expect.objectContaining({ data: { redis: 7, data_goes: true } }),
    );
});

it('says which Redis a new limit is for, and believes the server about the old one', () => {
    show(works, { now: { ...now(), status: { ...now().status!, limit_bytes: 64 * MIB } } });
    expect(text()).toContain('of 64 MB used');
    expect(document.querySelector('[role=meter]')!.getAttribute('aria-valuenow')).toBe('97');
    press('Raise limit');
    press('Save limit');
    expect(router.put).toHaveBeenCalledWith('/sites/shop/redis', { redis: 7, limit_mb: 128 }, expect.anything());
});

it('names a secret and never guesses it', () => {
    const secret = { ...line('CACHE_STORE', null, 'redis', 'your_value' as const), hidden: true };
    show({ ...none, settings: { ...none.settings, cache: [secret] } });
    expect(text()).toContain('Marked secret');
    press('Add Redis');
    expect(document.querySelector('dialog[open]')!.textContent).toContain('A secret');
});

it('says what a note is about', () => {
    const over = { kind: 'move', state: 'done', finished_at: new Date().toISOString(), note: 'Words.' } as const;
    show(works, { change: change({ ...over, note_about: 'jobs_left' }) });
    expect(text()).toContain('Some jobs are still in the old place');
    show(works, { change: change({ ...over, note_about: 'not_counted' }) });
    expect(text()).not.toContain('Some jobs are still in the old place');
    expect(text()).toContain('Sokmo could not count the old queue again');
    show(works, { change: change({ ...over, kind: 'add', note_about: 'queue_stays' }) });
    expect(text()).toContain('The queue did not move to Redis');
    show(works, { change: change({ ...over, kind: 'add', note_about: 'kept_yours' }) });
    expect(text()).toContain('Your own settings stayed as they were');
    expect(text()).not.toContain('jobs are still');
});

it('has one main button for each view', () => {
    const primary = () =>
        ['Add Redis', 'Move to Redis', 'Raise limit', 'Change limit', 'Connect shop']
            .flatMap(buttons)
            .filter((one) => one.className.includes('text-fg-on-accent')).length;
    show(none);
    expect(primary()).toBe(1);
    show(works);
    expect(primary()).toBe(1);
    show(works, { now: now({}, 119) });
    expect(buttons('Raise limit')).toHaveLength(1);
    expect(primary()).toBe(1);
});

it('shows the steps while Redis is added, also when the server has it already', () => {
    show(none, { change: change({}) });
    expect(text()).toContain('Redis is being added.');
    expect(buttons('Add Redis')).toHaveLength(0);
    show({ ...works, connected: false }, { change: change({ step: 'environment' }) });
    expect(text()).toContain('Setup on fra-app-1');
    expect(text()).not.toContain('Change limit');
});

it('says that Redis comes after the setup of a new site, and what it will keep', () => {
    const places = { cache: true, queue: true, sessions: false };
    show(none, { change: change({ step: 'setup', state: 'queued', places }) });
    expect(text()).toContain('Redis comes after the setup of the site.');
    expect(buttons('Add Redis')).toHaveLength(0);
    // The queue goes there too, so nothing says that it stays behind.
    expect(text()).not.toContain('You can move the queue to Redis later');
    const waits = 'The server is busy with a backup. Try again when it is done.';
    show(none, { change: change({ step: 'setup', state: 'queued', places, error: waits }) });
    expect(text()).toContain(waits);
    // Nothing goes on by itself after a setup that failed.
    const failed = { ...site, setup_status: 'failed' as const };
    show(none, { site: failed, change: change({ step: 'setup', state: 'queued', places }) });
    expect(text()).toContain('press Retry setup');
    expect(text()).not.toContain('nothing for you to do');
});

it('leaves everything as it is while a change or a deploy runs', () => {
    const off = (name: string) => (buttons(name)[0] as HTMLButtonElement).disabled;
    show(works, { change: change({ kind: 'limit' }) });
    expect(off('Change limit') && off('Move to Redis') && off('Remove Redis')).toBe(true);
    show(works, { waits: 'A deploy is running.' });
    expect(off('Change limit') && off('Move to Redis') && off('Remove Redis')).toBe(true);
    show(none, { waits: 'A deploy is running.' });
    expect(off('Add Redis')).toBe(true);
    expect(text()).toContain('A deploy is running.');
});

it('gives a viewer the facts and no button', () => {
    show(works, { canManage: false });
    expect(text()).toContain('62 MB');
    for (const name of ['Change limit', 'Move to Redis', 'Remove Redis']) expect(buttons(name)).toHaveLength(0);
    show(none, { canManage: false });
    expect(buttons('Add Redis')).toHaveLength(0);
    expect(text()).toContain('Owners and admins of the team can add Redis.');
});

it('says what to do when the server cannot have one', () => {
    show({ ...none, agent: { server: 'a', has: '0.18.0', needs: '0.19.0' } }, { now: null });
    expect(buttons('Add Redis')).toHaveLength(0);
    press('Update the agent');
    expect(document.querySelector('dialog[open]')!.textContent).toContain('sokmo-agent');
    show({ ...none, highest: null, suggested: null, choices: [] });
    expect(buttons('Add Redis')).toHaveLength(0);
    expect(text()).toContain('fra-app-1 has no room for one more Redis.');
});

it('gives a command that works for the person, or the way to a key', () => {
    show(works);
    expect(text()).toContain('for that you need a key on this site');
    show(works, {
        access: { can_connect: true, user: 'shop', host: '203.0.113.10', port: 2222 } as never,
    });
    expect(text()).toContain('ssh shop@203.0.113.10 -p 2222 -t valkey-cli -s /run/shop-redis/redis.sock');
});

it('names the sites that can open it too', () => {
    show({ ...works, shares_user_with: ['blog'] });
    expect(text()).toContain('Only shop and blog can open it. It has no port, so it needs no password.');
    show(works);
    expect(text()).toContain('Only shop can open it. It has no port, so it needs no password.');
});

it('asks the server when it opens, and again after a change', () => {
    show(works, { now: undefined, change: change({ kind: 'limit' }) });
    expect(router.reload).not.toHaveBeenCalled();
    show(works, { now: undefined, change: change({ kind: 'limit', state: 'done' }) });
    expect(router.reload).toHaveBeenCalledWith(expect.objectContaining({ only: ['redis_now'] }));
});

it('closes a dialog when its Redis is replaced by another one', () => {
    const another = { ...works, redis: { ...works.redis!, id: 8 } };
    const open = () => document.querySelector('dialog[open]');
    const lost = (page: SiteRedis) => ({ ...page, connected: false });
    for (const [name, wrap] of [
        ['Remove Redis', (page: SiteRedis) => page],
        ['Change limit', (page: SiteRedis) => page],
        ['Move to Redis', (page: SiteRedis) => page],
        ['Connect shop', lost],
    ] as const) {
        show(wrap(works));
        press(name);
        expect(open(), name).not.toBeNull();
        // A poll with the same Redis leaves it open.
        show(wrap({ ...works, choices: [64, 128, 256, 512] }));
        expect(open(), name).not.toBeNull();
        show(wrap(another));
        expect(open(), name).toBeNull();
        // It does not come back with the next poll either.
        show(wrap(works));
        expect(open(), name).toBeNull();
    }
    expect(router.delete).not.toHaveBeenCalled();
    expect(router.put).not.toHaveBeenCalled();
});

it('waits while nobody knows what the server has', () => {
    const unsure = { ...works, connected: false, redis: { ...works.redis!, unsure: true } };
    const over = { state: 'failed', finished_at: new Date().toISOString() } as const;
    const error = 'fra-app-1 did not answer for two hours, so Sokmo stopped waiting.';
    // The server answers again, and the panel did not settle it yet.
    show(unsure, { change: change({ ...over, error }) });
    expect(text()).toContain('Sokmo does not know yet what the server has.');
    expect(text()).toContain(error);
    expect(buttons('Connect shop')).toHaveLength(0);
    expect((buttons('Remove Redis')[0] as HTMLButtonElement).disabled).toBe(true);
    expect((buttons('Change limit')[0] as HTMLButtonElement).disabled).toBe(true);
});

it('names a queue that no worker looks at before the queue moves', () => {
    const dialog = () => document.querySelector('dialog[open]')!.textContent;
    show(works);
    press('Move to Redis');
    expect(dialog()).toContain('the workers look for them there');
    show({ ...works, unwatched: 'mails' }, { site: { ...site, queues: ['emails'] } });
    expect(dialog()).not.toContain('the workers look for them there');
    expect(dialog()).toContain('Your app puts new jobs in the queue mails, and your workers look only at emails.');
});

it('takes no key of the settings for the name of a queue', () => {
    show({ ...works, unwatched: 'REDIS_QUEUE' }, { site: { ...site, queues: ['emails'] } });
    press('Move to Redis');
    const dialog = document.querySelector('dialog[open]')!.textContent;
    expect(dialog).toContain('REDIS_QUEUE on the page Environment says where your app puts new jobs');
    expect(dialog).toContain('your workers look only at emails.');
    expect(dialog).not.toContain('Name that queue in Settings');
});

it('names a queue that no worker looks at before the removal too', () => {
    const page = { ...works, places: { cache: true, queue: true, sessions: false } };
    const mails = { ...site, queues: ['mails'] };
    show({ ...page, unwatched: 'emails' }, { site: mails });
    press('Remove Redis');
    expect(text()).toContain('Your app puts new jobs in the queue emails, and your workers look only at mails.');
    act(() => root.render(null));
    // Without the queue in Redis, the removal moves none.
    show({ ...works, unwatched: 'emails' }, { site: mails });
    press('Remove Redis');
    expect(text()).not.toContain('Your app puts new jobs');
});

const half = { ...none, redis: { id: 7, limit_mb: 64, version: null, unsure: false } };
const down = { running: false, version: null, used_bytes: null, limit_bytes: 64 * MIB, jobs: null };

it('finishes a setup that was cut off with the same request', () => {
    show(half, { now: now({ status: down }) });
    expect(text()).toContain('The setup of Redis is not finished.');
    expect(text()).not.toContain('start it again every second');
    expect(buttons('Look again')).toHaveLength(0);
    expect(buttons('Remove Redis')).toHaveLength(1);
    press('Finish setup');
    expect(router.post).toHaveBeenCalledWith(
        '/sites/shop/redis',
        expect.objectContaining({ redis: 7, limit_mb: 64, cache: true }),
        expect.anything(),
    );
});

it('finishes a setup with what somebody chose for it', () => {
    const chosen = change({ state: 'failed', places: { cache: false, queue: true, sessions: false } });
    show(half, { now: now({ status: down }), change: chosen });
    const after = document.querySelector('[aria-labelledby=redis-changes]')!.textContent;
    expect(after).toContain('RedisQueueMySQL');
    expect(text()).toContain('Redis takes over the queue right away.');
    expect(text()).not.toContain('takes over the cache');
    press('Finish setup');
    expect(router.post.mock.calls[0][1]).toEqual({ redis: 7, limit_mb: 64, queue: true, replaces: [] });
});

it('leaves the queue of an unfinished setup when no worker looks where it would go', () => {
    const chosen = change({ state: 'failed', places: { cache: true, queue: true, sessions: false } });
    const more = { now: now({ status: down }), change: chosen, site: { ...site, queues: ['default'] } };
    show({ ...half, unwatched: 'emails' }, more);
    expect(text()).toContain('Your app puts new jobs in the queue emails, and your workers look only at default.');
    press('Finish setup');
    expect(router.post.mock.calls[0][1]).toEqual({ redis: 7, limit_mb: 64, cache: true, replaces: [] });
});

it('asks again when another Redis came while somebody read which settings are replaced', () => {
    const connection = [line('REDIS_CLIENT', 'predis', 'phpredis', 'your_value')];
    const page = { ...half, settings: { ...half.settings, connection } };
    const open = () => document.querySelector('dialog[open]');
    const more = { now: now({ status: down }) };
    for (const [before, after] of [
        [page, { ...page, redis: { ...half.redis, id: 8 } }],
        [page, { ...page, redis: null }],
        [{ ...page, redis: null }, page],
    ]) {
        show(before, more);
        press(before.redis ? 'Finish setup' : 'Add Redis');
        expect(open()).not.toBeNull();
        show(before, more);
        expect(open()).not.toBeNull();
        show(after, more);
        expect(open()).toBeNull();
    }
    expect(router.post).not.toHaveBeenCalled();
});

it('calls a Redis that answers no unfinished setup', () => {
    show({ ...half, connected: true });
    expect(text()).toContain('Redis is running.');
    expect(buttons('Finish setup')).toHaveLength(0);
    expect(buttons('Change limit')).toHaveLength(1);
});

it('offers the way in only where it leads somewhere', () => {
    show(half, { now: now({ status: down }) });
    press('Remove Redis');
    expect(buttons('Connect from my computer')).toHaveLength(0);
    act(() => root.render(null));
    show(works);
    press('Remove Redis');
    press('Connect from my computer');
    expect(document.querySelector('details[open]')!.textContent).toContain('Connect from my computer');
});

it('names the connections and no numbers when the cache shares one', () => {
    show({ ...none, unfit: 'one_connection' });
    expect(text()).toContain('Take REDIS_CACHE_CONNECTION, REDIS_QUEUE_CONNECTION and SESSION_CONNECTION out');
    expect(text()).not.toContain('REDIS_DB');
    expect(buttons('Add Redis')).toHaveLength(0);
});

it('says that a removal that was cut off goes on by itself', () => {
    const page = { ...none, redis: { id: 7, limit_mb: 128, version: '8.1.1', unsure: true } };
    show(page, { now: now({ status: { ...down, removing: true } }) });
    expect(text()).toContain('Redis is not deleted yet.');
    expect(text()).toContain('Sokmo finishes this by itself');
});

it('keeps a queue out of Redis that only the app could find there', () => {
    show({ ...works, queue_elsewhere: true });
    expect(text()).toContain('REDIS_QUEUE_CONNECTION');
    expect(buttons('Move to Redis')).toHaveLength(0);
    act(() => root.render(null));
    show({ ...none, queue_elsewhere: true });
    expect(text()).toContain('REDIS_QUEUE_CONNECTION');
    expect(text()).not.toContain('You can move the queue to Redis later');
});

it('says that older answers can come back with the cache', () => {
    show(works);
    act(() => document.querySelector<HTMLButtonElement>('[aria-label^="Cache"], [aria-label*="Cache"]')?.click());
    act(() =>
        [...document.querySelectorAll<HTMLElement>('[role=option]')]
            .find((one) => one.textContent?.includes('MySQL'))!
            .click(),
    );
    expect(document.querySelector('dialog[open]')!.textContent).toContain('older saved answers can come back');
    press('Move to MySQL');
    expect(router.put.mock.calls[0][1]).toEqual({ redis: 7, cache: false, replaces: [] });
});

const queueReason =
    'DB_QUEUE has a $ in its line, so Sokmo cannot tell the name of your queue. Enter the plain name on the Environment page first.';

it('shows why a queue name cannot move before offering a confirmation', () => {
    show({ ...works, queue_blocked: queueReason });
    expect(text()).toContain(queueReason);
    expect(buttons('Move to Redis')).toHaveLength(0);
    expect(text()).not.toContain('the workers look for them there');
    show({ ...none, queue_blocked: queueReason });
    expect(text()).toContain(queueReason);
    expect(text()).not.toContain('You can move the queue to Redis later');
});

it('withdraws the promise to find jobs when the queue name changes while the dialog is open', () => {
    show(works);
    press('Move to Redis');
    show({ ...works, queue_blocked: queueReason });
    expect(text()).toContain(queueReason);
    expect(text()).not.toContain('the workers look for them there');
    expect(buttons('Move to Redis').some((button) => !button.disabled)).toBe(false);
});

it('finishes setup without moving a queue whose name is uncertain', () => {
    const chosen = change({ state: 'failed', places: { cache: true, queue: true, sessions: false } });
    show({ ...half, queue_blocked: queueReason }, { now: now({ status: down }), change: chosen });
    press('Finish setup');
    expect(router.post.mock.calls[0][1]).toEqual({ redis: 7, limit_mb: 64, cache: true, replaces: [] });
});

it.each(['kind', 'step', 'state'] as const)('shows an unknown %s only until the change ends', (field) => {
    const saved = change({ [field]: 'unknown' });
    show(none, { change: saved });
    expect(text()).toContain('Update Sokmo to see how the Redis change went.');
    expect(text()).not.toContain('Redis is being added');
    expect(text()).not.toContain('What Sokmo will set');
    expect(buttons('Add Redis')).toEqual([]);
    show(works, { change: saved });
    expect(text()).toContain('Unknown');
    expect(buttons('Remove Redis').some((button) => !button.disabled)).toBe(false);
    const ended = { ...saved, finished_at: new Date().toISOString() };
    show(works, { now: now({ status: down }), change: ended });
    expect(text()).toContain('Redis does not answer.');
    expect(text()).not.toContain('Update Sokmo');
    show(works, { change: ended });
    press('Change limit');
    expect(document.querySelector('dialog[open]')).not.toBeNull();
});

it.each([{ step: 'unknown' }, { state: 'unknown' }] as const)('finishes what somebody chose after %j', (over) => {
    const places = { cache: false, queue: true, sessions: false };
    const finished_at = new Date().toISOString();
    show(half, { now: now({ status: down }), change: change({ state: 'failed', places, finished_at, ...over }) });
    press('Finish setup');
    expect(router.post.mock.calls[0][1]).toEqual({ redis: 7, limit_mb: 64, queue: true, replaces: [] });
});
