// @vitest-environment happy-dom
import { act, useMemo, useRef, useState } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { QueuePanel } from '@/pages/Sites/Queue';
import Show from '@/pages/Sites/Show';
import { siteDetail } from '@/lib/siteTesting';
import type { SiteBuild } from '@/types/models';
import type { SiteShowPageProps } from '@/types/pages';

const mock = vi.hoisted(() => ({
    put: vi.fn(),
    post: vi.fn(),
    reload: vi.fn(),
    visit: vi.fn(),
    on: vi.fn(() => () => {}),
    request: vi.fn(() => new Promise(() => {})),
}));
vi.mock('@inertiajs/react', () => ({
    Link: ({ href, children, ...props }: React.ComponentProps<'a'> & { onSuccess?: unknown }) => {
        delete props.onSuccess;
        return (
            <a href={href} {...props}>
                {children}
            </a>
        );
    },
    router: mock,
    http: { getClient: () => mock },
    usePage: () => ({ url: location.pathname, props: {} }),
    usePoll: (interval: number, ask: () => object, options: { background: string }) =>
        useMemo(() => {
            let timer: ReturnType<typeof setInterval>;
            return {
                start: () =>
                    (timer = setInterval(() => {
                        if (!document.hidden || options.background !== 'pause') mock.reload(ask());
                    }, interval)),
                stop: () => clearInterval(timer),
            };
            // eslint-disable-next-line react-hooks/exhaustive-deps
        }, []),
    useForm: (initial: Record<string, unknown>) => {
        const [data, setData] = useState(initial);
        const [errors, setErrors] = useState<Record<string, string>>({});
        const sent = useRef((all: object) => all);
        return {
            data,
            errors,
            isDirty: JSON.stringify(data) !== JSON.stringify(initial),
            setData: (key: string | object, value: unknown) =>
                setData((old) => (typeof key === 'string' ? { ...old, [key]: value } : { ...key })),
            clearErrors: () => setErrors({}),
            reset: () => setData(initial),
            setDefaults: () => {},
            transform: (change: (all: object) => object) => {
                sent.current = change;
            },
            put: (url: string, options: { onError: () => void }) =>
                mock.put(url, sent.current(data), (failed: Record<string, string>) => {
                    setErrors(failed);
                    options.onError();
                }),
        };
    },
}));

const site = siteDetail({
    name: 'store',
    slug: 'store',
    base_dir: '/home/app/store',
    repository: 'acme/store',
    binary_name: 'store',
    runtime: 'go',
    release_id: 1,
    release_sha: 'abc',
    port: 8001,
    workers: 2,
    queues: ['high'],
});
const props = {
    tab: 'settings',
    site,
    domains: {
        others: [{ name: 'old.example.com', role: 'redirect' }],
        app_url: 'main',
        needs_agent: false,
    },
    answers_day: {
        from: '2026-12-21T12:00:00Z',
        at: '2026-12-22T11:30:00Z',
        every: 3600,
        since: null,
        steps: [],
        deploys: [],
    },
    deployments: [],
    releases_kept: 0,
    rollback_target: null,
    pulse: [],
    latest_steps: [],
    uptime_days: [],
    can_manage: true,
    can_deploy: true,
    daemons: [],
} as unknown as SiteShowPageProps;

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.stubGlobal('matchMedia', () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
    vi.clearAllMocks();
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});
const show = (more: Partial<SiteShowPageProps> = {}) => act(() => root.render(<Show {...props} {...more} />));
const button = (name: string, within: ParentNode = document) =>
    [...within.querySelectorAll('button')].find((one) => one.textContent?.startsWith(name));
const press = (name: string, within?: ParentNode) => act(() => button(name, within)!.click());
const sheet = () => document.querySelector('dialog[open]');

it('opens a setting in a sheet, keeps it as a draft and saves it on the page', () => {
    show();
    expect(document.querySelector('input[type=number]')).toBeNull();
    press('Queue workers2');
    press('Done', sheet()!);
    expect(button('Save')).toBeUndefined();

    press('Queue workers2');
    act(() => sheet()!.querySelector<HTMLButtonElement>('[aria-label="More workers"]')!.click());
    press('Done', sheet()!);
    expect(sheet()).toBeNull();
    expect(button('Queue workers3')!.textContent).toContain('Not saved yet');

    press('Save 1 change');
    expect(mock.put.mock.calls[0]![0]).toBe('/sites/shop');
    expect(mock.put.mock.calls[0]![1]).toEqual({ workers: 3 });
    act(() => void mock.put.mock.calls[0]![2]({ workers: 'The server has no room for 3.' }));
    expect(document.querySelector('[role=alert]')?.textContent).toContain('The server has no room for 3.');
    expect(button('Queue workers3')!.textContent).toContain('Needs a change');
});

it('saves only what the person changed, also when somebody else saved in the meantime', () => {
    const type = (value: string) => {
        const field = sheet()!.querySelector<HTMLInputElement>('input')!;
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(field, value);
        act(() => void field.dispatchEvent(new Event('input', { bubbles: true })));
    };
    show();
    press('Namestore');
    type('shop');
    press('Done', sheet()!);
    show({ site: { ...site, workers: 4 } });
    expect(button('Queue workers4')!.textContent).not.toContain('Not saved yet');
    expect(button('Nameshop')!.textContent).toContain('Not saved yet');
    press('Save 1 change');
    expect(mock.put.mock.calls[0]![1]).toEqual({ name: 'shop' });

    // The same field: the draft stays, and wins when it is saved.
    show({ site: { ...site, name: 'market', workers: 4 } });
    press('Save 1 change');
    expect(mock.put.mock.calls[1]![1]).toEqual({ name: 'shop' });
    press('Cancel');
    expect(button('Namemarket')).toBeDefined();
    expect(button('Save')).toBeUndefined();
});

it.each([
    ['somebody who can only look', { can_deploy: false, can_manage: false }],
    ['a site before its first deploy', { site: { ...site, release_id: null, release_sha: null } }],
])('keeps the menu of the pages in sight for %s', (_, more) => {
    show({ tab: 'logs', ...more });
    const pages = document.querySelector('[aria-label="Pages and actions"]')!;
    expect(pages.textContent).toContain('Logs');
    expect(pages.closest('.max-lg\\:sr-only')).toBeNull();
});

it.each(['overview', 'deployments', 'build'] as const)('notices a later push on %s and pauses while hidden', (tab) => {
    vi.useFakeTimers();
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
    try {
        const command = { value: null, suggestion: null, custom: false };
        const build = {
            builds_on: 'server',
            last: [],
            memory: { limit_mib: 600, suggested_mib: 600, free_mib: 1300, peak_mib: null },
            commands: { install: command, before_live: command, after_live: command },
            waiting_push: null,
            frontend: null,
            composer: null,
        } as unknown as SiteBuild;
        const page = tab === 'build' ? { tab, build, site: { ...site, runtime: 'php' as const } } : { tab };
        show(page);
        if (tab === 'build') {
            act(() =>
                [...document.querySelectorAll('button')]
                    .find((one) => one.textContent?.includes('Before going live'))!
                    .click(),
            );
            const draft = sheet()!.querySelector('textarea');
            Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')!.set!.call(
                draft,
                'php artisan check',
            );
            act(() => void draft!.dispatchEvent(new Event('input', { bubbles: true })));
        }
        mock.reload.mockClear();
        act(() => void vi.advanceTimersByTime(60_000));
        expect(mock.reload).not.toHaveBeenCalled();
        hidden.mockReturnValue(false);
        act(() => void vi.advanceTimersByTime(15_000));
        expect(mock.reload).toHaveBeenCalledOnce();
        const ask = mock.reload.mock.calls[0][0];
        expect(ask.only).toEqual(['deploy_news']);
        const quiet = {
            release_id: site.release_id,
            id: null,
            status: null,
            failure: null,
            build: null,
            state: null,
            push: null,
        };
        ask.onBeforeUpdate({ props: { deploy_news: quiet } });
        expect(mock.reload).toHaveBeenCalledOnce();
        const changes = [{ id: 'new' }, { status: 'failed' }, { release_id: 2 }, { failure: '2026-12-21T10:00:00Z' }];
        const ofBuild = tab === 'build' ? [{ build: 'new' }, { state: 'waiting' }, { push: '1234567' }] : [];
        for (const one of [...changes, ...ofBuild]) {
            mock.reload.mockClear();
            ask.onBeforeUpdate({ props: { deploy_news: { ...quiet, ...one } } });
            expect(mock.reload, JSON.stringify(one)).toHaveBeenCalledOnce();
            expect(mock.reload.mock.calls[0][0].only).toContain(tab === 'build' ? 'build' : 'failed_build');
        }
        mock.reload.mockClear();
        hidden.mockReturnValue(true);
        const push = { ...quiet, id: 'new', status: 'running', build: 'new', state: 'waiting' };
        ask.onBeforeUpdate({ props: { deploy_news: push } });
        expect(mock.reload).not.toHaveBeenCalled();
        hidden.mockReturnValue(false);
        // Preserved form errors make Inertia skip onSuccess.
        ask.onBeforeUpdate({ props: { deploy_news: push, errors: { install: 'Check the command.' } } });
        expect(mock.reload).toHaveBeenCalledOnce();
        const only = mock.reload.mock.calls[0][0].only;
        expect(only).toEqual(expect.arrayContaining(['deployments', 'site', 'latest_steps', 'failed_build', 'fleet']));
        if (tab === 'build') expect(only).toContain('build');
        else expect(only).toEqual(expect.arrayContaining(['releases_kept', 'rollback_target']));
        const deployment = {
            id: 'new',
            status: 'running',
            sha: '1234567',
            message: 'A push',
            created_at: '2026-12-21T10:00:00Z',
        };
        const last = [
            {
                deployment_id: 'new',
                state: 'waiting',
                sha: '1234567',
                steps: {},
                at: deployment.created_at,
                peak_mib: null,
                total_ms: null,
            },
        ] as SiteBuild['last'];
        show({ ...page, build: { ...build, last }, deployments: [deployment] as SiteShowPageProps['deployments'] });
        if (tab === 'build') {
            expect(document.body.textContent).toContain('1234567 waits for its turn');
            expect(sheet()?.querySelector('textarea')?.value).toBe('php artisan check');
            // The build has a clock of its own while it runs.
            show({ ...page, build: { ...build, last } });
            mock.reload.mockClear();
            act(() => void vi.advanceTimersByTime(15_000));
            expect(new Set(mock.reload.mock.calls.flatMap(([asked]) => asked.only))).toEqual(new Set(['build']));
        } else {
            expect(document.querySelector('a[href="/deployments/new"]')).not.toBeNull();
        }
        hidden.mockReturnValue(true);
        mock.reload.mockClear();
        act(() => void vi.advanceTimersByTime(30_000));
        expect(mock.reload).not.toHaveBeenCalled();
    } finally {
        hidden.mockRestore();
        vi.useRealTimers();
    }
});

it.each(['overview', 'deployments'] as const)('follows on %s each minute what changes without a deploy', (tab) => {
    vi.useFakeTimers();
    try {
        let page: Partial<SiteShowPageProps> = { tab };
        show(page);
        // The page gets only what it asks for.
        const aMinuteLater = (now: Partial<SiteShowPageProps>) => {
            mock.reload.mockClear();
            act(() => void vi.advanceTimersByTime(60_000));
            const asked = mock.reload.mock.calls.map(([ask]) => ask.only).filter((only) => only[0] !== 'deploy_news');
            expect(asked).toHaveLength(1);
            page = { ...page, ...Object.fromEntries(Object.entries(now).filter(([prop]) => asked[0].includes(prop))) };
            show(page);
            return asked[0];
        };
        expect(document.body.textContent).not.toContain('Down');
        const only = aMinuteLater({ site: { ...site, status: 'down' } });
        expect(document.body.textContent).toContain('Down');
        const deploys = ['deployments', 'latest_steps', 'failed_build', 'releases_kept', 'rollback_target'];
        expect(only).toEqual(expect.arrayContaining([...deploys, 'fleet']));
        if (tab === 'overview') expect(only).toEqual(expect.arrayContaining(['pulse', 'outage', 'answers_day']));
        aMinuteLater({ site: { ...site, removing: true } });
        expect(document.body.textContent).toContain('Removing…');
    } finally {
        vi.useRealTimers();
    }
});

it('asks for the values that wait for a build again when another release is live', () => {
    const waits = {
        tab: 'environment',
        env_keys: [{ key: 'VITE_API_URL', type: 'config' }],
        env_next_build: [{ key: 'VITE_API_URL', type: 'config' }],
    } as Partial<SiteShowPageProps>;
    show(waits);
    expect(document.body.textContent).toContain('changed after the live build');
    mock.reload.mockClear();
    show({ ...waits, site: { ...site, status: 'down' } });
    expect(mock.reload).not.toHaveBeenCalled();
    show({ ...waits, site: { ...site, release_id: 2 } });
    expect(mock.reload).toHaveBeenCalledExactlyOnceWith({ only: ['env_next_build'] });
    mock.reload.mockClear();
    // Somebody else can save another key while a change of the environment waits.
    show({ ...waits, site: { ...site, release_id: 2, environment_status: 'pending' } });
    expect(mock.reload).not.toHaveBeenCalled();
    show({ ...waits, site: { ...site, release_id: 2, environment_status: 'applied' } });
    expect(mock.reload).toHaveBeenCalledExactlyOnceWith({ only: ['env_next_build'] });
    mock.reload.mockClear();
    show({ tab: 'settings', site: { ...site, release_id: 3 } });
    expect(mock.reload).not.toHaveBeenCalled();
});

it('asks for what the build leaves out together with the keys, while the first build of a frontend runs', () => {
    vi.useFakeTimers();
    try {
        const long = `VITE_${'L'.repeat(100)}`;
        const before = {
            tab: 'environment',
            env_keys: [{ key: long, type: 'config' }],
            env_left_out: {},
            deployments: [{ id: 'd1', status: 'running', release_id: 1 }],
        } as unknown as Partial<SiteShowPageProps>;
        show({ ...before, site: { ...site, builds_on: 'server', builds_frontend: false } });
        mock.reload.mockClear();
        act(() => void vi.advanceTimersByTime(3000));
        expect(mock.reload).toHaveBeenCalledOnce();
        // The server answers with exactly these, so nothing old stays beside something new.
        const { only } = mock.reload.mock.calls[0]![0] as { only: string[] };
        const now: Partial<SiteShowPageProps> = {
            site: { ...site, builds_on: 'server', builds_frontend: true },
            env_left_out: { [long]: 'name' },
        };
        const asked = Object.fromEntries(Object.entries(now).filter(([key]) => only.includes(key)));
        show({ ...before, ...asked });
        expect(document.body.textContent).toContain('Not in the build: use at most 100 letters');
        expect(document.body.textContent).not.toContain('every visitor can read it');
    } finally {
        vi.useRealTimers();
    }
});

it('has everything about a domain in its sheet', () => {
    show();
    press('old.example.com');
    const text = sheet()!.textContent;
    for (const words of ['Open the domain', 'Make main', 'Show the same site', 'Remove']) expect(text).toContain(words);
    press('Remove', sheet()!);
    expect(sheet()!.textContent).toContain('Remove old.example.com?');
});

it('has Deploy in the menu where the bar would cover the page', () => {
    show({ tab: 'logs' });
    expect(document.querySelector('.site-actions')).toBeNull();
    act(() => document.querySelector<HTMLButtonElement>('[aria-label="More actions for store"]')!.click());
    expect(document.querySelector('[role=menu]')?.textContent).toContain('Deploy now');
    expect(document.querySelector('[role=menu]')?.textContent).toContain('Roll back');
});

it('opens a failed job with its error and what can be done', () => {
    const failed = [
        { job_id: '83', name: 'SendMail', queue: 'high', failed_at: '2026-12-20T00:00:00Z', error: 'No route\nat 1' },
    ];
    act(() =>
        root.render(
            <QueuePanel
                site={site}
                canDeploy
                states={null}
                status={{ state: 'ready', counts_jobs: true, failed_store: 'here', queues: [], failed }}
            />,
        ),
    );
    expect(button('Retry', document.querySelector('ul')!)).toBeUndefined();
    press('SendMail');
    expect(sheet()!.textContent).toContain('at 1');
    press('Retry', sheet()!);
    expect(mock.post.mock.calls[0]!.slice(0, 2)).toEqual(['/sites/shop/queue', { action: 'retry', job_id: '83' }]);
});

it('keeps both ways after a failed deletion until the server confirms it began', () => {
    const stopped = { ...site, removal_error: 'Could not remove the site.', set_up: false };
    const page = {
        tab: 'overview' as const,
        database_choice: 'server' as const,
        ssh_access: { agent: true } as SiteShowPageProps['ssh_access'],
        database_host: { needs_setup: true } as SiteShowPageProps['database_host'],
    };
    show({ ...page, site: stopped });
    expect(button('Run setup')).toBeDefined();
    expect(button('Retry deletion')).toBeDefined();

    const finish_removal = 'The server has already begun to remove this site. Retry deletion to finish.';
    for (const setup_status of ['ok', 'failed'] as const) {
        const partial = { ...stopped, finish_removal, setup_status };
        show({ ...page, site: partial });
        expect(document.body.textContent).toContain(`${finish_removal} Could not remove the site.`);
        expect(document.body.textContent).not.toContain('your role');
        expect(document.body.textContent).not.toContain('no database until');
        expect(button('Run setup')).toBeUndefined();
        expect(button('Retry setup')).toBeUndefined();
        expect(button('Deploy now')?.disabled ?? true).toBe(true);
        expect(button('Retry deletion')).toBeDefined();
    }
    const never = { ...stopped, finish_removal, release_id: null, release_sha: null };
    show({ ...page, site: never });
    expect(document.body.textContent).not.toContain('online');
    show({ ...page, tab: 'deployments', site: never });
    expect(document.body.textContent).not.toContain('Finish site setup');
    show({ ...page, site: { ...stopped, finish_removal } });
    press('Retry deletion');
    expect(sheet()!.textContent).toContain('Delete store?');
    expect(button('Continue', sheet()!)).toBeDefined();
});

it.each(['pending', 'ok'] as const)('shows an unknown database program state when setup is %s', (setup_status) => {
    show({
        tab: 'overview',
        site: { ...site, setup_status, database_kind: 'mysql' },
        database_choice: 'local',
        setup_database: {
            server_id: 'one',
            server_name: 'db-1',
            kind: 'mysql',
            version: '9.7',
            state: 'unknown',
            log: [],
            error: null,
            started_at: '2026-12-21T12:00:00Z',
            finished_at: null,
        },
    });
    expect(document.body.textContent).toContain('MySQL 9.7 · Unknown');
    expect(document.body.textContent).not.toContain('Installing MySQL');
    expect(button('Retry setup')).toBeUndefined();
});

it('says that the setup is unknown and offers nothing that would start beside it', () => {
    show({ tab: 'overview', site: { ...site, status: 'unknown', setup_status: 'unknown' } });
    expect(document.body.textContent).toContain('The status of the site setup is unknown');
    expect(document.body.textContent).toContain('Unknown');
    expect(button('Retry setup')).toBeUndefined();
    expect(button('Deploy now')?.disabled ?? true).toBe(true);
});

it('offers the first deploy only when the server would take it', () => {
    const first = (more: Partial<SiteShowPageProps>) => {
        show({ tab: 'deployments', site: { ...site, release_id: null, release_sha: null }, ...more });
        return document.querySelector('main, body')!.textContent!;
    };
    expect(first({})).toContain('Deploy the latest build from main.');
    // A removal that stopped closed the login of the database.
    const host = { needs_setup: true } as SiteShowPageProps['database_host'];
    expect(first({ database_host: host })).toContain('Finish site setup before the first deploy.');
});

it('waits for setup when the server says the site is not ready, even without the database panel', () => {
    const first = { ...site, release_id: null, release_sha: null, set_up: false };
    show({ tab: 'deployments', site: first });
    expect(document.body.textContent).toContain('Finish site setup before the first deploy.');
    show({ tab: 'overview', site: first });
    expect(document.body.textContent).not.toContain('Deploy now');
});

it('keeps the failed step reachable beside a long commit in both Releases lists', () => {
    const message = 'Search'.repeat(100);
    const deploy = {
        status: 'succeeded',
        trigger: 'push',
        actor: 'GitHub',
        cause: null,
        findings: null,
        restored_healthy: null,
        created_at: '2026-12-22T11:00:00Z',
    } as const;
    for (const tab of ['overview', 'deployments'] as const) {
        show({
            tab,
            site: { ...site, release_id: 2 },
            deployments: [
                { ...deploy, id: 'live', release_id: 2, sha: 'abc', message, failed_after_live_step: 10 },
                { ...deploy, id: 'older', release_id: 1, sha: 'def', message: 'Before' },
            ],
        });
        const row = document.querySelector('tr[data-item="live"]')!;
        expect(row.textContent).toContain('Serving');
        expect(row.querySelector('a[href="/deployments/live"]')?.getAttribute('title')).toBe(message);
        const warning = row.querySelector<HTMLAnchorElement>('a[href="/deployments/live#step-10"]')!;
        expect(warning?.textContent).toBe('The command after going live failed');
        expect(warning.closest('.stretch-link')).toBeNull();
        warning.focus();
        expect(document.activeElement).toBe(warning);
        expect(document.querySelectorAll('tr a[href*="#step-"]')).toHaveLength(1);
    }
});

it('dates the serving release and the rollback dialog from the switch after the build', () => {
    const live_at = '2026-12-22T11:08:00Z';
    const deployment = {
        id: 'current',
        release_id: 2,
        status: 'succeeded',
        sha: 'abc',
        message: 'Search',
        created_at: '2026-12-22T11:00:00Z',
        live_at,
    };
    show({
        tab: 'overview',
        site: { ...site, release_id: 2 },
        deployments: [deployment] as SiteShowPageProps['deployments'],
        rollback_target: { release_id: 1, live_id: 2, sha: 'def', message: 'Before' },
    });
    expect.soft(document.querySelector('[data-item="current"] time')?.getAttribute('datetime')).toBe(live_at);
    press('Roll back');
    expect(sheet()?.querySelector('time')?.getAttribute('datetime')).toBe(live_at);
});

it('explains a newer site language once and offers no work', () => {
    for (const tab of ['overview', 'settings', 'deployments', 'backups'] as const) {
        show({ tab, site: { ...site, runtime: 'unknown', setup_status: tab === 'overview' ? 'unknown' : 'ok' } });
        expect(document.body.textContent).toContain(site.name);
        expect(document.body.textContent).toContain(site.domain);
        expect(document.body.textContent).toContain('The language of this site is unknown');
        expect(
            document.body.textContent?.match(/A newer version of Sokmo saved it\. Update Sokmo to change this site\./g),
        ).toHaveLength(1);
        for (const action of ['Deploy now', 'Run setup', 'Retry setup', 'Remove site', 'Queue workers']) {
            expect(button(action)).toBeUndefined();
        }
    }
});
