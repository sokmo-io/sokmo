// @vitest-environment happy-dom
import { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vite-plus/test';

import { siteDetail } from '@/lib/siteTesting';
import type { SiteDetail } from '@/types/models';

import { FirstDeploy } from './FirstDeploy';
import { MissingAddress } from './MissingAddress';
import { PasteEnv } from './PasteEnv';

const mock = vi.hoisted(() => ({ post: vi.fn(), request: vi.fn() }));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<object>()),
    router: { post: mock.post, on: () => () => {} },
}));
vi.mock('@/lib/panelHttp', async (original) => ({ ...(await original<object>()), panelJson: mock.request }));

let root: Root;
const text = () => document.body.textContent ?? '';
const button = (label: string) =>
    [...document.querySelectorAll('button')].find((item) => item.textContent?.includes(label));
const show = (node: ReactNode) => act(async () => root.render(node));
const press = (label: string) => act(async () => button(label)!.click());

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
    mock.request.mockReturnValue(new Promise(() => {}));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.clearAllMocks();
});

const site = siteDetail();
const list = (changes: Partial<SiteDetail> = {}, rest = {}) => (
    <FirstDeploy
        site={{ ...site, ...changes }}
        keys={['APP_ENV', 'APP_KEY', 'DATABASE_URL']}
        canManage
        canDeploy
        onEnvironment={vi.fn()}
        onDeploy={vi.fn()}
        {...rest}
    />
);

it('offers the first deploy only after the setup, and only to people who may', async () => {
    await show(list());
    expect(text()).toContain('Set up on web-1: Done');
    expect(text()).toContain('3 keys set.');
    expect(button('Deploy now')).toBeDefined();
    for (const setup_status of ['pending', 'running', 'failed'] as const) {
        await show(list({ setup_status }));
        expect(button('Deploy now')).toBeUndefined();
        expect(text()).toContain('Possible once the setup is done.');
    }
    await show(list({}, { canDeploy: false, canManage: false }));
    expect(button('Deploy now')).toBeUndefined();
    expect(button('Open environment')).toBeUndefined();
    expect(text()).toContain('shop.example.com must point to 203.0.113.7.');
});

describe('what the example file asks for', () => {
    const answer = (asked: object | number) =>
        mock.request.mockImplementation(({ url }: { url: string }) =>
            !url.endsWith('/environment/asked')
                ? new Promise(() => {})
                : typeof asked === 'number'
                  ? Promise.reject(Object.assign(new Error(), { response: { status: asked } }))
                  : Promise.resolve(asked),
        );
    /** After the answer. */
    const seen = async (node: ReactNode) => {
        await show(node);
        await act(async () => new Promise((done) => setTimeout(done, 5)));
    };
    const unknown = 'Sokmo can’t know which ones are missing.';
    const links = () => [...document.querySelectorAll('a')].map((link) => link.getAttribute('href'));

    it('names each one with a way to add it, and does not say that it is missing', async () => {
        answer({ names: ['STRIPE_SECRET', 'MAPS_KEY'], more: 5 });
        await seen(list());
        expect(mock.request).toHaveBeenCalledWith(expect.objectContaining({ url: '/sites/shop/environment/asked' }));
        expect(text()).toContain('3 keys set.');
        expect(text()).toContain('if your app needs them:');
        expect(text()).toContain('Environment: To do');
        expect(text()).toContain('and 5 more');
        expect(text()).not.toMatch(/missing/i);
        expect(links()).toEqual(['/sites/shop/environment?key=STRIPE_SECRET', '/sites/shop/environment?key=MAPS_KEY']);
        // It stops nobody.
        expect(button('Deploy now')?.disabled).toBe(false);
    });

    it('speaks of one, and of none', async () => {
        answer({ names: ['MAPS_KEY'], more: 0 });
        await seen(list());
        expect(text()).toContain('Add this one too, if your app needs it:');
        expect(text()).not.toMatch(/and \d+ more/);

        answer({ names: [], more: 0 });
        await seen(list({ id: 'blog' }));
        expect(text()).toContain('Sokmo found no other empty key in .env.example.');
        expect(links()).toEqual([]);
    });

    describe('beside what Sokmo filled in', () => {
        const filled = ['APP_URL', 'APP_DEBUG', 'CACHE_STORE', 'QUEUE_CONNECTION', 'SESSION_DRIVER', 'DATABASE_URL'];
        const before = { filled, app_key: false, in_database: true, first_site: true };
        const opener = () => button('What is filled in?');

        it('is done when the file asks for nothing else, and only then', async () => {
            answer({ names: [], more: 0 });
            await seen(list({}, { before }));
            expect(text()).toContain('Environment: Done');
            expect(text()).toContain('Sokmo filled in 6 keys for you. No need to copy .env.example.');

            answer({ names: ['MAPS_KEY'], more: 0 });
            await seen(list({ id: 'asks' }, { before }));
            expect(text()).toContain('Environment: To do');

            answer({ names: null, more: 0 });
            await seen(list({ id: 'no-file' }, { before }));
            expect(text()).toContain('Environment: To do');
            expect(text()).toContain(unknown);
            expect(text()).not.toContain('No need to copy');
        });

        it('explains it by itself for the first site, and later when asked', async () => {
            answer({ names: [], more: 0 });
            await seen(list({}, { before }));
            expect(opener()?.getAttribute('aria-expanded')).toBe('true');
            expect(text()).toContain('Database, address, user, password');
            expect(text()).toContain('Web address, and debug is off');
            expect(text()).toContain('Cache and queue, in the database');
            expect(text()).toContain('App key, a new one comes with the first deploy');
            expect(text()).toContain('The old APP_KEY, before the first deploy, if you move an app here');
            expect(links()).toEqual(['/sites/shop/environment?paste=1']);

            await seen(list({ id: 'second' }, { before: { ...before, first_site: false } }));
            expect(text()).not.toContain('Sokmo did this');
            await press('What is filled in?');
            expect(text()).toContain('Sokmo did this');
        });

        it('claims nothing that a person changed, and asks for nothing that is there', async () => {
            answer({ names: [], more: 0 });
            const changed = { ...before, filled: ['APP_URL'], app_key: true };
            await seen(list({}, { before: changed, keys: ['APP_URL', 'APP_DEBUG', 'MAIL_HOST'] }));
            expect(text()).not.toMatch(/Database,|debug is off|Cache and/);
            expect(text()).toContain('App key, the one you added');
            expect(text()).not.toContain('The old APP_KEY');
            expect(text()).not.toContain('Mail,');
            expect(text()).toContain('Payments, like STRIPE_SECRET');
        });

        it('says where the cache is, also with another database address, and without a database', async () => {
            answer({ names: [], more: 0 });
            const own = filled.filter((key) => key !== 'DATABASE_URL');
            await seen(list({}, { before: { ...before, filled: own } }));
            expect(text()).not.toContain('Database, address');
            expect(text()).toContain('Cache and queue, in the database');
            await seen(list({}, { before: { ...before, filled: own, in_database: false } }));
            expect(text()).toContain('Cache and sessions, in files');
        });

        it('says what is in Redis, and what stays in the database', async () => {
            answer({ names: [], more: 0 });
            const own = filled.filter((key) => key !== 'CACHE_STORE' && key !== 'QUEUE_CONNECTION');
            const in_redis = { cache: true, queue: true, sessions: false };
            await seen(list({}, { before: { ...before, filled: own, in_redis } }));
            expect(text()).toContain('Cache and queue, in Redis');
            expect(text()).toContain('Sign-ins, in the database');
            // A place that a person chose is not called filled in.
            await seen(list({ id: 'own' }, { before: { ...before, filled: ['APP_URL'], in_redis } }));
            expect(text()).toContain('Cache and queue, in Redis');
            expect(text()).not.toContain('Sign-ins,');
        });

        it('is not done while the server lacks the last change', async () => {
            answer({ names: [], more: 0 });
            await seen(list({ environment_status: 'failed' }, { before }));
            expect(text()).toContain('Environment: Failed');
            expect(text()).toContain('The last change did not reach the server.');
            await seen(list({ environment_status: 'pending' }, { before }));
            expect(text()).toContain('Environment: To do');
        });

        it('offers no way to paste to people who only look', async () => {
            await seen(list({}, { before, canManage: false }));
            expect(text()).toContain('Sokmo did this');
            expect(links()).toEqual([]);
        });
    });

    it('keeps the general sentence without a file or an answer', async () => {
        answer({ names: null, more: 0 });
        await seen(list());
        expect(text()).toContain(unknown);
        for (const [at, status] of [404, 409, 429, 502].entries()) {
            answer(status);
            await seen(list({ id: `site-${at}` }));
            expect(text()).toContain(unknown);
        }
    });

    it('reads the file again for another branch, repository or key, and drops the older answer', async () => {
        const waiting: Array<(asked: object) => void> = [];
        mock.request.mockImplementation(({ url }: { url: string }) =>
            url.endsWith('/environment/asked') ? new Promise((done) => waiting.push(done)) : new Promise(() => {}),
        );
        const reply = (at: number, name: string) => act(async () => waiting[at]({ names: [name], more: 0 }));
        await seen(list());
        await seen(list({ branch: 'staging' }));
        expect(waiting).toHaveLength(2);
        await reply(1, 'SANDBOX_TOKEN');
        await reply(0, 'STRIPE_SECRET');
        expect(links()).toEqual(['/sites/shop/environment?key=SANDBOX_TOKEN']);

        // The same site, as the page reads it each minute.
        await seen(list({ branch: 'staging' }));
        expect(waiting).toHaveLength(2);

        await seen(list({ branch: 'staging', repository: 'acme/store' }));
        expect(waiting).toHaveLength(3);
        expect(links()).toEqual([]);
        await seen(list({ branch: 'staging', repository: 'acme/store' }, { keys: ['APP_ENV', 'APP_KEY', 'NEW'] }));
        expect(waiting).toHaveLength(4);
    });

    it('stops waiting for an answer that never comes', async () => {
        vi.useFakeTimers();
        try {
            await show(list());
            await act(async () => vi.advanceTimersByTimeAsync(9_000));
            expect(text()).toContain('Reading .env.example');
            await act(async () => vi.advanceTimersByTimeAsync(4_000));
            expect(text()).not.toContain('Reading .env.example');
            expect(text()).toContain(unknown);
        } finally {
            vi.useRealTimers();
        }
    });

    it('keeps an answer after the time to wait is over', async () => {
        vi.useFakeTimers();
        try {
            answer({ names: ['MAPS_KEY'], more: 0 });
            await show(list());
            await act(async () => vi.advanceTimersByTimeAsync(5));
            await act(async () => vi.advanceTimersByTimeAsync(60_000));
            expect(links()).toEqual(['/sites/shop/environment?key=MAPS_KEY']);
        } finally {
            vi.useRealTimers();
        }
    });

    it('asks nothing for somebody who cannot change the environment', async () => {
        await seen(list({}, { canManage: false }));
        // The step about the build asks something of its own.
        expect(mock.request).not.toHaveBeenCalledWith(
            expect.objectContaining({ url: expect.stringContaining('environment/asked') }),
        );
        expect(text()).toContain(unknown);
    });
});

it('names the setting, the file and the restart for a panel without HTTPS', async () => {
    await show(
        <MissingAddress
            address={{ current: 'http://203.0.113.9', file: '/srv/panel/.env', local: false, docker: false }}
        />,
    );
    for (const words of ['http://203.0.113.9', '/srv/panel/.env', 'APP_URL=https://', 'systemctl restart']) {
        expect(text()).toContain(words);
    }
    await show(<MissingAddress address={{ current: 'http://localhost', file: '.env', local: true, docker: false }} />);
    expect(text()).not.toContain('systemctl');
    await show(
        <MissingAddress address={{ current: 'http://localhost', file: '/x/.env', local: false, docker: true }} />,
    );
    for (const words of ['docker rm -f sokmo', '-v sokmo-data:/data', '-e APP_URL=https://']) {
        expect(text()).toContain(words);
    }
    expect(text()).not.toMatch(/systemctl|\/x\/\.env/);
});

it('compares a pasted .env first and saves only what is ticked, once', async () => {
    mock.request.mockResolvedValue({
        keys: [
            { key: 'MAIL_TOKEN', state: 'new' },
            { key: 'APP_ENV', state: 'changed', hold: 'The site’s own value fits a live site.' },
            { key: 'LOG_LEVEL', state: 'same' },
        ],
    });
    await show(
        <PasteEnv
            siteId="shop"
            open
            initial={'MAIL_TOKEN=hunter2\nAPP_ENV=local\nLOG_LEVEL=info\nbroken hunter3'}
            live
            healthPath="/up"
            onClose={vi.fn()}
        />,
    );
    expect(text()).toContain('1 note about the text');
    await press('Check 3 keys');
    expect(mock.request).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({ url: '/sites/shop/environment/import/preview' }),
    );
    expect(mock.post).not.toHaveBeenCalled();
    expect(text()).toContain('1 the same: LOG_LEVEL');
    expect(text()).toContain('The site’s own value fits a live site.');
    expect(document.body.innerHTML).not.toMatch(/hunter[23]/);

    await press('Save 1 key and restart');
    expect(mock.post).toHaveBeenCalledExactlyOnceWith(
        '/sites/shop/environment/import',
        { entries: [{ key: 'MAIL_TOKEN', value: 'hunter2', expand: false }], restart: true, replace_app_key: null },
        expect.anything(),
    );
});
