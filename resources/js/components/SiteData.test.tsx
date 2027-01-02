// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vite-plus/test';
import Show from '@/pages/Sites/Show';
import Deployment from '@/pages/Deployments/Show';
import { QueuePanel } from '@/pages/Sites/Queue';
import { siteTabHref } from '@/lib/siteParts';
import { siteDetail } from '@/lib/siteTesting';
import type { SiteQueue, QueueStatus, SiteShowPageProps, SiteTab } from '@/types/pages';

const mock = vi.hoisted(() => ({
    props: {} as Record<string, unknown>,
    request: vi.fn(),
    reload: vi.fn(),
    post: vi.fn(),
    visit: vi.fn(),
    start: vi.fn(),
    stop: vi.fn(),
}));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: mock,
    http: { getClient: () => mock },
    usePage: () => ({ url: location.pathname + location.search + location.hash, props: mock.props }),
    usePoll: () => mock,
    useForm: (data: object) => ({ data, errors: {} }),
}));

const site = siteDetail({
    name: 'store',
    domain: 'shop.test',
    binary_name: 'store',
    runtime: 'go',
    workers: 2,
    queues: ['high', 'default'],
});
const props: SiteShowPageProps = {
    tab: 'database',
    answers_day: {
        from: '2026-12-21T12:00:00Z',
        at: '2026-12-22T11:30:00Z',
        every: 3600,
        since: null,
        steps: [],
        deploys: [],
    },
    site,
    deployments: [],
    releases_kept: 0,
    rollback_target: null,
    pulse: [],
    latest_steps: [],
    uptime_days: [],
    can_manage: false,
    can_deploy: false,
    daemons: [
        {
            kind: 'worker',
            unit_name: 'shop-worker@.service',
            status: 'failed',
            last_run_at: null,
            last_run_failed: null,
            checked_at: null,
            stopped_at: null,
        },
    ],
    worker_states: ['active', 'failed'],
    database: {
        name: 'shop_2',
        role: 'shop_2',
        facts: { version: 18, connections: 2, bytes: 4096, tables: 1, largest: [{ name: 'public.jobs', bytes: 1024 }] },
    },
    queue: { connection: 'database', driver: 'database' as const, waits_for_restart: false },
    queue_status: {
        state: 'missing',
        counts_jobs: true,
        failed_store: 'here',
        missing_tables: ['jobs', 'failed_jobs'],
        queues: [],
        failed: [],
    },
};
const status: QueueStatus = {
    state: 'ready',
    counts_jobs: true,
    failed_store: 'here',
    queues: [{ queue: 'high', pending: 2, oldest_seconds: 45, reserved: 1, failed: 1 }],
    failed: [
        {
            job_id: '83',
            name: '<b>Mail</b>',
            queue: 'high',
            failed_at: '2026-12-20T00:00:00Z',
            error: 'First line\n<script>bad()</script>',
        },
    ],
};
let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.clearAllMocks();
    mock.request.mockReset();
    history.replaceState(null, '', '/sites/shop/database');
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    localStorage.clear();
    vi.unstubAllGlobals();
});
/** The page that the server sends for the address of a part. */
function open(tab: SiteTab, query = '') {
    history.replaceState(null, '', siteTabHref('shop', tab) + query);
    act(() => root.render(<Show key={tab} {...props} tab={tab} />));
}
function click(label: string, selector = 'button') {
    const button = Array.from(document.querySelectorAll<HTMLButtonElement>(selector)).find(
        (el) => el.querySelector('span:not(.grid)')?.textContent?.trim() === label || el.textContent?.trim() === label,
    );
    act(() => button!.click());
}

it('opens Database, gates the tunnel by personal access and refreshes statistics', () => {
    act(() => root.render(<Show {...props} />));
    expect(document.querySelector('[data-part="database"]')?.textContent).toBe('Page: DatabaseUp');
    expect(document.body.textContent).toContain('PostgreSQL 18');
    expect(document.body.textContent).toContain('jobs');
    expect(document.body.textContent).toContain('SSH access in Settings');
    expect(document.body.textContent).not.toContain('postgres://');
    click('Refresh');
    expect(mock.reload).toHaveBeenCalledWith(expect.objectContaining({ headers: { 'X-Sokmo-Refresh': 'database' } }));
    act(() =>
        root.render(
            <Show
                {...props}
                ssh_access={{
                    user: 'shop',
                    host: '192.0.2.1',
                    port: 22,
                    keys: [],
                    shared_sites: [],
                    available: [],
                    agent: true,
                    can_connect: true,
                    database_tunnel: 'ssh -N -L 5433:127.0.0.1:5432 shop@192.0.2.1',
                }}
            />,
        ),
    );
    expect(document.body.textContent).toContain('ssh -N -L 5433:127.0.0.1:5432 shop@192.0.2.1');
    expect(document.body.textContent).toContain('postgres://shop_2@127.0.0.1:5433/shop_2');
});

it('opens the page of the build, where saving its settings leads to', () => {
    open('build');
    expect(document.body.textContent).toContain('Build');
    expect(document.querySelector('[href="/sites/shop/settings"]')).not.toBeNull();
});

it('offers Restart on Queue only when a release may be running', () => {
    const show = (release: Partial<typeof site>) => {
        act(() =>
            root.render(
                <Show {...props} tab="queue" can_deploy site={{ ...site, ...release }} worker_states={['inactive']} />,
            ),
        );
        return [...document.querySelectorAll('button')].map((button) => button.textContent?.trim());
    };
    expect(show({ status: 'waiting' })).not.toContain('Restart');
    for (const release of [{ release_id: 1 }, { running_sha: 'ab1234' }, { release_unknown: true }]) {
        expect(show(release)).toContain('Restart');
        expect(document.body.textContent).not.toContain('The workers start with the first deploy.');
    }
});

it('polls only on Queue and handles both empty states and per-instance unit states', () => {
    open('queue');
    expect(mock.start).toHaveBeenCalled();
    expect(document.body.textContent).toContain('This app has no queue tables. Run its migrations.');
    expect(document.body.textContent).toContain('./store migrate --force');
    expect(document.body.textContent).toContain('shop-worker@1.serviceRunning');
    expect(document.body.textContent).toContain('shop-worker@2.serviceFailed');
    act(() =>
        root.render(
            <Show
                key="queue"
                {...props}
                tab="queue"
                queue_status={{ state: 'unsupported', failed_store: 'unknown', queues: [], failed: [] }}
            />,
        ),
    );
    expect(document.body.textContent).toContain('This site has no database that Sokmo can look into');
    act(() => root.render(<Show key="queue" {...props} tab="queue" queue_status="locked" />));
    expect(document.body.textContent).toContain('A table is in use, for example by a migration.');
    mock.stop.mockClear();
    open('database');
    expect(mock.stop).toHaveBeenCalled();
});

it('escapes job text and asks before retrying all jobs', () => {
    act(() => root.render(<QueuePanel site={props.site} queue={props.queue} status={status} canDeploy={false} />));
    expect(document.body.textContent).not.toContain('Retry');
    expect(document.body.textContent).toContain('<b>Mail</b>');
    expect(document.querySelector('script')).toBeNull();
    expect(document.querySelector('summary')?.textContent).toBe('First line');
    expect(document.querySelector('pre')?.textContent).toContain('<script>bad()</script>');
    act(() => root.render(<QueuePanel site={props.site} queue={props.queue} status={status} canDeploy />));
    click('Retry all');
    expect(mock.post).not.toHaveBeenCalled();
    expect(document.querySelector('dialog[open]')?.textContent).toContain('Retry all failed jobs?');
    click('Retry all', 'dialog[open] button');
    expect(mock.post).toHaveBeenCalledWith('/sites/shop/queue', { action: 'retry_all' }, expect.anything());
});

function journal(messages: string[], cursor: string | null, missing = false) {
    return {
        status: 200,
        data: JSON.stringify({
            lines: messages.map((msg) => ({ t: '2026-12-21T00:00:00Z', msg })),
            cursor,
            missing,
        }),
    };
}

it('reopens a linked journal line and only remembers wrap and times across remounts', async () => {
    mock.request.mockResolvedValue(journal(['ready', 'started'], 's=1'));
    await act(async () => open('logs'));
    await act(async () => click('Worker'));
    expect(location.search).toBe('?source=worker');
    const tool = (label: string) => document.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`)!;
    act(() => tool('Wrap long lines').click());
    act(() => tool('Show times').click());
    click('Live');
    act(() => document.querySelector<HTMLAnchorElement>('a[aria-label="Line 2"]')!.click());
    expect(location.hash).toBe('#L2');
    expect(localStorage.getItem('sokmo:log-wrap')).toBe('off');
    expect(localStorage.getItem('sokmo:log-times')).toBe('off');
    expect(localStorage.length).toBe(2);

    await act(async () => root.render(<Show key="reload" {...props} tab="logs" />));
    expect(mock.request.mock.lastCall?.[0].url).toBe('/sites/shop/logs/lines?source=worker&lines=200');
    expect(document.querySelector('#L2')?.classList.contains('bg-info-muted')).toBe(true);
    expect(tool('Wrap long lines').getAttribute('aria-pressed')).toBe('false');
    expect(tool('Show times').getAttribute('aria-pressed')).toBe('false');
    const live = Array.from(document.querySelectorAll('button')).find((button) => button.textContent === 'Live');
    expect(live?.getAttribute('aria-pressed')).toBe('false');
    await act(async () => click('Web'));
    expect(location.search).toBe('');
    expect(location.hash).toBe('');
});

it('falls back to the web journal for an unknown source', async () => {
    mock.request.mockResolvedValueOnce(journal(['ready'], 's=1'));
    await act(async () => open('logs', '?source=unknown'));
    expect(mock.request.mock.calls[0][0].url).toBe('/sites/shop/logs/lines?source=web&lines=200');
});

it('reads the selected journal and filters framework levels, panics and stack frames', async () => {
    const request = mock.request
        .mockResolvedValueOnce(journal(['web ready'], 's=1'))
        .mockResolvedValueOnce(
            journal(
                [
                    '@1 2026-12-21T00:00:00.000000Z  WARN app: slow',
                    '@2 time=2026-12-21T00:00:00Z level=ERROR msg="failed"',
                    '@2 time=2026-12-21T00:00:00Z level=WARN msg="error recovered"',
                    '@2 panic: broken',
                    '@2 stack backtrace:',
                    '@2     0: app::run',
                    '@1 {"level":"warning","message":"retry"}',
                ],
                's=2',
            ),
        )
        .mockResolvedValueOnce(journal([], null, true));
    await act(async () => open('logs'));
    expect(request.mock.calls[0][0].url).toBe('/sites/shop/logs/lines?source=web&lines=200');
    expect(document.body.textContent).toContain('web ready');
    await act(async () => click('Worker'));
    expect(request.mock.calls[1][0].url).toContain('source=worker');
    expect(document.body.textContent).not.toContain('web ready');
    expect(document.querySelector('[aria-label^="Download store-worker-"]')).toBeTruthy();
    const filters = document.querySelectorAll<HTMLButtonElement>('[aria-label="Show lines"] button');
    act(() => filters[1].click());
    const log = document.querySelector('[role="log"]')!;
    expect(log.textContent).toContain('slow');
    expect(log.textContent).toContain('retry');
    expect(log.textContent).toContain('error recovered');
    expect(log.textContent).not.toContain('failed');
    act(() => filters[2].click());
    expect(log.textContent).toContain('failed');
    expect(log.textContent).toContain('panic');
    expect(log.textContent).toContain('app::run');
    expect(log.textContent).not.toContain('slow');
    await act(async () => click('Scheduler'));
    expect(document.body.textContent).toContain('No scheduler unit');
});

it('polls only a visible live tab and keeps the cursor across idle polls', async () => {
    vi.useFakeTimers();
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false);
    try {
        const request = mock.request
            .mockResolvedValueOnce(journal(['first'], 's=a;i=1'))
            .mockResolvedValueOnce(journal([], null))
            .mockResolvedValueOnce(journal(['second'], 's=a;i=2'))
            .mockResolvedValueOnce(journal([], null));
        await act(async () => open('logs'));
        const tick = () =>
            act(async () => {
                await vi.advanceTimersByTimeAsync(3000);
            });
        await tick();
        expect(request).toHaveBeenCalledTimes(1);
        click('Live');
        hidden.mockReturnValue(true);
        await tick();
        expect(request).toHaveBeenCalledTimes(1);
        hidden.mockReturnValue(false);
        await tick();
        await tick();
        expect(request.mock.calls[1][0].url).toContain('since=s%3Da%3Bi%3D1');
        expect(request.mock.calls[2][0].url).toBe(request.mock.calls[1][0].url);
        expect(document.querySelector('[role="log"]')?.textContent).toMatch(/first.*second/);
        click('Live');
        await tick();
        expect(request).toHaveBeenCalledTimes(3);
        click('Live');
        await act(async () => click('Worker'));
        expect(request.mock.calls[3][0].url).toBe('/sites/shop/logs/lines?source=worker&lines=200');
        expect(document.body.textContent).toContain('No log lines yet');
        open('database');
        await tick();
        expect(request).toHaveBeenCalledTimes(4);
    } finally {
        hidden.mockRestore();
        vi.useRealTimers();
    }
});

it('loads a larger tail without duplicating lines or folding different workers together', async () => {
    const messages = Array.from({ length: 200 }, (_, i) => `@${1 + (i % 2)} job ${i}`);
    const request = mock.request
        .mockResolvedValueOnce(journal([], null))
        .mockResolvedValueOnce(journal(messages, 's=c'))
        .mockResolvedValueOnce(journal(['@1 older', ...messages, '@2 newer'], 's=d'));
    await act(async () => open('logs'));
    await act(async () => click('Worker'));
    expect(document.querySelectorAll('[data-line]')).toHaveLength(200);
    const first = document.querySelector('[data-line]')!.getAttribute('data-line');
    await act(async () => click('Load more'));
    expect(request.mock.calls[2][0].url).toBe('/sites/shop/logs/lines?source=worker&lines=400');
    expect(document.querySelectorAll('[data-line]')).toHaveLength(202);
    expect(document.querySelector(`[data-line="${first}"]`)?.textContent).toContain('@1 job 0');
    expect(document.querySelector(`[data-line="${Number(first) - 1}"]`)?.textContent).toContain('@1 older');
    expect(document.querySelector(`[data-line="${Number(first) + 200}"]`)?.textContent).toContain('@2 newer');
    expect(document.body.textContent).not.toContain('Load more');
});

it.each([390, 1440])(
    'opens a successful deployment log on demand on phones and by default on desktop at %i px',
    (width) => {
        const previous = window.innerWidth;
        window.innerWidth = width;
        const t = '2026-12-20T00:00:00Z';
        try {
            act(() =>
                root.render(
                    <Deployment
                        site={props.site}
                        can_deploy={false}
                        deployment={{
                            id: 'deploy',
                            sha: 'abcdef0',
                            full_sha: 'abcdef0'.padEnd(40, '1'),
                            actor: 'Ada',
                            trigger: 'manual',
                            message: 'Ship it',
                            status: 'succeeded',
                            created_at: t,
                            started_at: t,
                            finished_at: t,
                            cause: null,
                            findings: null,
                            restored_healthy: null,
                        }}
                        steps={[{ position: 1, key: 'build', label: 'Build', status: 'ok', duration_ms: 12 }]}
                        log={[{ n: 1, t, step_key: 'build', msg: 'Compiled store', kind: 'info' }]}
                    />,
                ),
            );
            const log = document.querySelector<HTMLElement>('#deploy-log')!;
            expect(log.hidden).toBe(width < 1024);
            if (log.hidden) click('Show log');
            expect(log.textContent).toContain('Compiled store');
            click('Hide log');
            expect(log.hidden).toBe(true);
        } finally {
            window.innerWidth = previous;
        }
    },
);

it.each([390, 1440])('confirms a failed setup restart on the database host at %i px', (width) => {
    vi.stubGlobal('innerWidth', width);
    const database = { id: 'db', name: 'db-east', database: 'store', network: null, restart_required: true };
    const failed = {
        ...props.site,
        setup_status: 'failed' as const,
        setup_error: 'Restart PostgreSQL on db-east to bind its public address, then retry setup.',
    };
    const label = 'Restart PostgreSQL and retry';
    act(() => root.render(<Show {...props} site={failed} database_host={database} />));
    expect(document.body.textContent).not.toContain(label);
    act(() =>
        root.render(
            <Show {...props} site={failed} can_manage database_host={{ ...database, restart_required: false }} />,
        ),
    );
    expect(document.body.textContent).toContain('Retry setup');
    expect(document.body.textContent).not.toContain(label);
    act(() => root.render(<Show {...props} site={failed} can_manage database_host={database} />));
    click(label);
    expect(mock.post).not.toHaveBeenCalled();
    const dialog = document.querySelector('dialog[open]')!;
    expect(dialog.textContent).toContain('Restart PostgreSQL on db-east?');
    expect(dialog.textContent).toContain(
        'All sites using this database server will lose their connections for a few seconds',
    );
    click(label, 'dialog[open] button');
    expect(mock.post).toHaveBeenCalledExactlyOnceWith(
        '/servers/db/maintenance',
        { operation: 'restart_postgres', retry_site: 'shop' },
        expect.anything(),
    );
});

it('says beside any reason that the database may still be open', () => {
    const database = { id: 'db', name: 'db-east', database: 'store', network: null, restart_required: false };
    const site = { ...props.site, setup_status: 'failed' as const, setup_error: 'The disk of web-east is full.' };
    const warning = 'The database on db-east may still be open to this site.';
    const show = (setup_status: 'failed' | 'running' | 'pending', may_be_open: boolean) => {
        const page = { ...site, setup_status, setup_error: setup_status === 'failed' ? site.setup_error : null };
        act(() => root.render(<Show {...props} site={page} database_host={{ ...database, may_be_open }} />));
        return document.body.textContent;
    };
    expect(show('failed', true)).toContain(warning);
    expect(document.body.textContent).toContain('The disk of web-east is full.');
    expect(show('pending', true)).toContain(warning);
    // A setup that runs opens it itself.
    expect(show('running', true)).not.toContain(warning);
    expect(show('failed', false)).not.toContain(warning);
});

it('offers the setup when a deletion that stopped took the database away', () => {
    const host = { id: 'db', name: 'db-east', database: 'store', network: null, restart_required: false };
    const site = { ...props.site, setup_status: 'ok' as const, removal_error: 'Could not remove the site.' };
    const show = (more: { needs_setup: boolean; may_be_open?: boolean }, can_manage = true) => {
        act(() =>
            root.render(<Show {...props} site={site} can_manage={can_manage} database_host={{ ...host, ...more }} />),
        );
        return document.body.textContent;
    };
    expect(show({ needs_setup: true })).toContain('This site has no database until its setup runs again.');
    expect(show({ needs_setup: true, may_be_open: true })).toContain('This site may have no database until');
    expect(show({ needs_setup: true }, false)).not.toContain('Run setup');
    expect(show({ needs_setup: false })).not.toContain('no database until');
    show({ needs_setup: true });
    click('Run setup');
    expect(mock.post).toHaveBeenCalledExactlyOnceWith('/sites/shop/setup', {}, expect.anything());
});

it.each([
    ['db-east', '/servers/db#host-key'],
    ['web-east', '/servers/web#host-key'],
])('sends a changed host key of %s to the page of that server', (name, href) => {
    const site = {
        ...props.site,
        server_id: 'web',
        server_name: 'web-east',
        setup_status: 'failed' as const,
        setup_error: `Could not connect to ${name}. SECURITY: the SSH host key of 203.0.113.9 does not match`,
    };
    const database = { id: 'db', name: 'db-east', database: 'store', network: null, restart_required: false };
    act(() => root.render(<Show {...props} site={site} can_manage database_host={database} />));
    expect(document.body.textContent).toContain(`because ${name} showed a different SSH host key`);
    expect(document.querySelector('a[href$="#host-key"]')?.getAttribute('href')).toBe(href);
});

it.each([
    ['database_host_key', '/servers/db#host-key'],
    ['app_host_key', '/servers/web#host-key'],
    ['newer', undefined],
])('uses the setup code %s even when the sentence names another server', (code, href) => {
    const setup_error =
        code === 'database_host_key'
            ? 'The key changed.'
            : 'Could not connect to db-east. SECURITY: the SSH host key changed.';
    const site = {
        ...props.site,
        server_id: 'web',
        server_name: 'web-east',
        setup_status: 'failed' as const,
        setup_error,
        setup_error_code: code,
    };
    const database = { id: 'db', name: 'db-east', database: 'store', network: null, restart_required: false };
    act(() => root.render(<Show {...props} site={site} can_manage database_host={database} />));
    expect(document.body.textContent).toContain(setup_error);
    expect(document.querySelector('a[href$="#host-key"]')?.getAttribute('href')).toBe(href);
});

it('shows unfamiliar process names and keeps Restart for the known worker', () => {
    history.replaceState(null, '', '/sites/shop');
    const daemons: SiteShowPageProps['daemons'] = [
        { ...props.daemons[0], kind: 'unknown', unit_name: 'shop-extra.service', status: 'active' },
        { ...props.daemons[0], status: 'unknown' },
        {
            ...props.daemons[0],
            kind: 'scheduler',
            unit_name: 'shop-scheduler.timer',
            status: 'unknown',
            stopped_at: '2026-09-01T10:00:00Z',
        },
    ];
    const live = { ...props.site, release_id: 1 };
    for (const roomy of [false, true]) {
        vi.stubGlobal('matchMedia', () => ({ matches: roomy, addEventListener() {}, removeEventListener() {} }));
        act(() => root.render(<Show {...props} tab="overview" site={live} can_deploy daemons={daemons} />));
        const [extra, worker, timer] = document.querySelectorAll('[aria-labelledby="daemons-title"] > ul > li');
        expect(extra.textContent).toContain('Unknown');
        expect(extra.textContent).not.toContain('Running');
        expect(extra.textContent).not.toContain('Restart');
        expect(worker.textContent).toContain('Queue worker');
        expect(worker.textContent).toContain('Unknown');
        expect(worker.querySelector('[data-mark="waiting"]')).not.toBeNull();
        if (roomy) expect(worker.textContent).toContain('Restart');
        expect(timer.textContent).toContain('Not running');
    }
});

it('shows a stopped scheduler with its last run and opens its log', () => {
    history.replaceState(null, '', '/sites/shop');
    mock.request.mockReturnValue(new Promise(() => {}));
    const scheduler = {
        kind: 'scheduler',
        unit_name: 'shop-scheduler.timer',
        status: 'active',
        last_run_at: new Date(Date.now() - 180_000).toISOString(),
        last_run_failed: false,
        checked_at: new Date().toISOString(),
        stopped_at: null,
    } as const;
    const live = { ...props.site, release_id: 1 };
    act(() => root.render(<Show {...props} tab="overview" site={live} daemons={[scheduler]} />));
    expect(document.body.textContent).toContain('Last seen running 3\u00a0min ago');
    expect(document.body.textContent).not.toContain('Open the log');

    act(() =>
        root.render(
            <Show
                {...props}
                tab="overview"
                site={live}
                daemons={[{ ...scheduler, stopped_at: scheduler.checked_at }]}
            />,
        ),
    );
    expect(document.body.textContent).toContain('Not running');
    expect(document.body.textContent).toContain('Scheduled tasks are not running. Last run 3\u00a0min ago');
    click('Open the log');
    expect(mock.visit).toHaveBeenCalledWith('/sites/shop/logs?source=scheduler', expect.anything());
});

it('has sort buttons for the queues only when there is something to sort', () => {
    const heads = () => [...document.querySelectorAll('[aria-labelledby="queues-title"] button')].length;
    const show = (queues: QueueStatus) =>
        act(() => root.render(<QueuePanel site={props.site} queue={props.queue} status={queues} canDeploy={false} />));
    show(status);
    expect(heads()).toBe(0);
    if (status.state !== 'ready') throw new Error('the test needs a status that was read');
    show({ ...status, queues: [...status.queues, { ...status.queues[0], queue: 'low' }] });
    expect(heads()).toBeGreaterThan(0);
});

describe.each(['light', 'dark'])('Laravel support in %s mode', (theme) => {
    it.each([390, 1440].flatMap((width) => [1, 10, 400].map((count) => [width, count])))(
        'shows the date beside the site facts at %i px among %i sites',
        (width, count) => {
            document.documentElement.dataset.theme = theme;
            const counts = { sites_up: count, sites_down: 0, sites_deploying: 0, sites_waiting: 0 };
            mock.props = { fleet: { counts } };
            vi.stubGlobal('matchMedia', (query: string) => ({
                matches: width >= Number(/min-width: (\d+)/.exec(query)?.[1]),
                addEventListener() {},
                removeEventListener() {},
            }));
            const php = { ...site, runtime: 'php' as const, php_version: '8.4', release_id: 1 };
            const facts = () => document.getElementById('site-facts')!.parentElement!;
            const show = (major: number, laravel_support: typeof site.laravel_support) => {
                const live = { ...php, laravel_major: major, laravel_support };
                act(() => root.render(<Show {...props} tab="overview" site={live} />));
            };
            show(12, { state: 'ended', until: '2027-02-24', newer: 13 });
            expect(facts().textContent).toContain('Laravel 12 got its last security fixes on 24 February 2027.');
            expect(facts().querySelector('[data-mark="look"]')?.classList.contains('text-attention-fg')).toBe(true);
            show(13, { state: 'supported', until: '2028-03-17', newer: null });
            expect(facts().textContent).toContain('Laravel 13 gets security fixes until 17 March 2028.');
            expect(facts().querySelector('[data-mark="up"]')?.classList.contains('text-success-fg')).toBe(true);
            expect(document.body.textContent).not.toContain('last security fixes');
            show(14, undefined);
            expect(document.body.textContent).not.toContain('security fixes');
        },
    );

    afterEach(() => {
        mock.props = {};
        delete document.documentElement.dataset.theme;
    });
});

it('folds the facts of a site on a phone until somebody asks for them', () => {
    open('overview');
    const facts = document.getElementById('site-facts')!;
    const button = facts.querySelector<HTMLButtonElement>('button[aria-expanded]')!;
    expect(button.getAttribute('aria-expanded')).toBe('false');
    expect(facts.className).toContain('max-sm:[&_[data-more]]:hidden');
    act(() => button.click());
    expect(button.getAttribute('aria-expanded')).toBe('true');
    expect(facts.className).not.toContain('max-sm:[&_[data-more]]:hidden');
});

describe('the queue connection', () => {
    const ready: QueueStatus = { state: 'ready', counts_jobs: true, failed_store: 'here', queues: [], failed: [] };
    const elsewhere: QueueStatus = { ...ready, failed_store: 'elsewhere' };
    const page = (queue: SiteQueue, queue_status: QueueStatus | null = ready) => {
        history.replaceState(null, '', siteTabHref('shop', 'queue'));
        act(() =>
            root.render(
                <Show key="queue" {...props} can_deploy tab="queue" queue={queue} queue_status={queue_status} />,
            ),
        );
        return document.body.textContent;
    };
    const on = (connection: string | null, driver: SiteQueue['driver'], waits_for_restart = false) => ({
        connection,
        driver,
        waits_for_restart,
    });
    const buttons = () => [...document.querySelectorAll('button')].map((button) => button.textContent?.trim());

    it('is named, and jobs that wait elsewhere are not counted as none', () => {
        const text = page(on('sqs', 'sqs'));
        expect(text).toContain('Jobs go to Amazon SQS');
        expect(text).toContain('QUEUE_CONNECTION=sqs');
        expect(text).toContain('Sokmo does not count the jobs that wait there.');
        expect(text).toContain('No failed jobs');
        expect(text).not.toContain('Jobs by queue');
        expect(text).not.toContain('No job waits');
        expect(page(on('database', 'database'))).toContain('No job waits');
        expect(page(on('orders', 'other'))).toContain('Jobs go to orders');
        expect(page(on(null, 'other'))).toContain('Only the app can read QUEUE_CONNECTION.');
    });

    it('leads to the Redis from Sokmo, which counts the jobs, and not to one elsewhere', () => {
        const count = 'Sokmo does not count the jobs that wait there.';
        const lead = () => document.querySelector(`a[href="${siteTabHref('shop', 'redis')}"]`)?.textContent;
        const ours = page({ ...on('redis', 'redis'), in_site_redis: true });
        expect(ours).toContain('The Redis page shows how many are not done yet.');
        expect(ours).not.toContain(count);
        expect(lead()).toBe('Open Redis');
        expect(page({ ...on('redis', 'redis', true), in_site_redis: true })).toContain('has changed');
        expect(lead()).toBeUndefined();
        expect(page({ ...on('redis', 'redis'), in_site_redis: false })).toContain(count);
        expect(lead()).toBeUndefined();
    });

    it('says that no worker sees the jobs, and never that none failed', () => {
        for (const driver of ['sync', 'deferred', 'background', 'discard'] as const) {
            const text = page(on(driver, driver));
            expect(text).toContain(`Gets no jobs, because QUEUE_CONNECTION is ${driver}.`);
            expect(text).not.toContain('Takes jobs from');
            expect(text).not.toContain('Queues, first to last');
            expect(text).not.toContain('No failed jobs');
            expect(text).not.toContain('Jobs by queue');
            // Neither the missing tables nor a server that is away matter then.
            expect(page(on(driver, driver), { ...ready, state: 'missing' })).not.toContain('Run the migrations');
            expect(page(on(driver, driver), null)).not.toContain('unavailable');
        }
        expect(page(on('deferred', 'deferred'))).toContain('Jobs run right after the web request');
    });

    it('shows what is left in the database after a change of the connection', () => {
        if (status.state !== 'ready') throw new Error('the test needs a status that was read');
        const old = { ...status, failed: [{ ...status.failed[0], connection: 'database' }] };
        const text = page(on('sqs', 'sqs'), old);
        expect(text).toContain('Left in the database');
        expect(text).toContain('The workers do not take these.');
        expect(text).toContain('No worker takes jobs from database now. Retry sends them back there.');
        expect(text).toContain('from database');
        const same = { ...old, queues: [{ ...old.queues[0], pending: 0, reserved: 0 }] };
        same.failed = [{ ...old.failed[0], connection: 'sqs' }];
        expect(page(on('sqs', 'sqs'), same)).not.toContain('Left in the database');
        expect(page(on('sqs', 'sqs'), same)).not.toContain('from database');
        // Its workers do read the first of its connections, and that can be the database.
        expect(page(on('failover', 'failover'), old)).not.toContain('from database');
        expect(page(on('failover', 'failover'), old)).toContain('Jobs in the database');
    });

    it('says where failed jobs are when they are not in the database', () => {
        expect(page(on('sqs', 'sqs'), elsewhere)).toContain('This app keeps its failed jobs elsewhere.');
        const unsure = page(on('sqs', 'sqs'), { ...ready, failed_store: 'unknown' });
        expect(unsure).toContain('None in this database. The app may keep its failed jobs elsewhere.');
        expect(unsure).not.toContain('No failed jobs');
        // The jobs themselves still need their table.
        const missing_tables = ['jobs', 'failed_jobs'];
        const own = page(on('database', 'database'), { ...elsewhere, state: 'missing', missing_tables });
        expect(own).toContain('This app has no queue tables.');
        const missing = page(on('sqs', 'sqs'), { ...ready, state: 'missing', missing_tables });
        expect(missing).toContain('Failed jobs need the queue tables. Run the migrations.');
    });

    it('offers no Retry and no Delete for a table that the app may not use', () => {
        const failed = [{ ...status.failed[0], connection: 'database' }];
        page(on('database', 'database'), { ...ready, failed });
        for (const label of ['Retry', 'Delete', 'Retry all', 'Delete all failed']) expect(buttons()).toContain(label);
        for (const failed_store of ['elsewhere', 'unknown'] as const) {
            const text = page(on('database', 'database'), { ...ready, failed, failed_store });
            expect(text).toContain('<b>Mail</b>');
            expect(text).toContain('Sokmo does not change these.');
            for (const label of ['Retry', 'Delete', 'Retry all', 'Delete all failed'])
                expect(buttons()).not.toContain(label);
        }
    });

    it('reads one table without the other', () => {
        const failed = [{ ...status.failed[0], connection: 'database' }];
        const jobless = page(on('database', 'database'), { ...ready, failed, missing_tables: ['jobs'] });
        expect(jobless).toContain('This app has no table for its jobs. Run its migrations.');
        expect(jobless).not.toContain('No job waits');
        expect(jobless).toContain('<b>Mail</b>');
        // With Amazon SQS the app does not need that one.
        expect(page(on('sqs', 'sqs'), { ...ready, missing_tables: ['jobs'] })).not.toContain('migrations');
        const text = page(on('sqs', 'sqs'), { ...ready, missing_tables: ['failed_jobs'] });
        expect(text).toContain('This app has no table for its failed jobs. Run its migrations.');
        expect(text).not.toContain('No failed jobs');
    });

    it('does not take the silence of an old agent for missing tables', () => {
        // Agents before 0.17.0 say only this, also when one of the two tables is there.
        for (const connection of [on('database', 'database'), on('redis', 'redis')]) {
            const old = page(connection, { ...ready, state: 'missing' });
            expect(old).toContain('needs sokmo-agent 0.17.0');
            expect(old).not.toContain('igrations');
            const both = { ...ready, state: 'missing' as const, missing_tables: ['jobs', 'failed_jobs'] };
            expect(page(connection, both)).toContain('igrations');
        }
    });

    it('says nothing certain about the workers before their setup is done', () => {
        const queue = { ...status.failed[0], connection: 'database', queue: 'reports' };
        const show = (site: Partial<typeof props.site> & object) => {
            act(() =>
                root.render(
                    <Show
                        key="queue"
                        {...props}
                        site={{ ...props.site, queues: ['high'], ...site }}
                        tab="queue"
                        queue={on('database', 'database')}
                        queue_status={{ ...ready, failed: [queue], origins: [queue] }}
                    />,
                ),
            );
            return document.body.textContent;
        };
        const unsure = 'Until the setup is done, the workers can still take others.';
        expect(show({ setup_status: 'ok' })).toContain('No worker takes jobs from queue reports now.');
        expect(show({ setup_status: 'ok' })).not.toContain(unsure);
        for (const site of [
            { setup_status: 'ok', setup_waiting: true },
            { setup_status: 'running' },
            { setup_status: 'failed' },
            { setup_status: 'pending' },
        ] as const) {
            expect(show(site)).toContain(unsure);
            expect(show(site)).not.toContain('No worker takes jobs from queue');
        }
    });

    it('says nothing certain about a connection that waits for a restart', () => {
        const old = { ...status, failed: [{ ...status.failed[0], connection: 'database' }] };
        for (const driver of ['sync', 'sqs'] as const) {
            const text = page(on(driver, driver, true), old);
            expect(text).toContain('The queue connection has changed');
            expect(text).toContain('The app uses the new one after a restart or a deploy.');
            expect(text).not.toContain('Gets no jobs');
            expect(text).not.toContain('The workers do not take these.');
            expect(text).not.toContain('No worker takes jobs');
        }
    });

    it('warns about failures outside the list, and about a queue that no worker takes', () => {
        const failed = Array.from({ length: 50 }, (_, index) => ({
            ...status.failed[0],
            job_id: `${index + 1}`,
            connection: 'sqs',
        }));
        const origins = [
            { connection: 'sqs', queue: 'high' },
            { connection: 'database', queue: 'high' },
        ];
        expect(page(on('sqs', 'sqs'), { ...ready, failed, origins })).toContain(
            'No worker takes jobs from database now.',
        );
        click('Retry all');
        expect(document.body.textContent).toContain('No worker takes those from database.');
        // An older agent does not send them.
        page(on('sqs', 'sqs'), { ...ready, failed });
        expect(document.body.textContent).toContain('Sokmo cannot tell where the older ones go back to.');

        const queue = { ...status.failed[0], connection: 'database', queue: 'reports' };
        const taken = { ...props, site: { ...props.site, queues: ['high'] } };
        const show = (on: SiteQueue) =>
            act(() =>
                root.render(
                    <Show
                        key="queue"
                        {...taken}
                        tab="queue"
                        queue={on}
                        queue_status={{ ...ready, failed: [queue], origins: [queue] }}
                    />,
                ),
            );
        show(on('database', 'database'));
        expect(document.body.textContent).toContain('No worker takes jobs from queue reports now.');
        queue.connection = 'sqs';
        queue.queue = 'https://sqs.eu-central-1.amazonaws.com/123456789012/high';
        show(on('sqs', 'sqs'));
        expect(document.body.textContent).not.toContain('No worker takes jobs from');
        // Only PHP records the whole address. A plain name can be compared.
        queue.queue = 'reports';
        show(on('sqs', 'sqs'));
        expect(document.body.textContent).toContain('No worker takes jobs from queue reports now.');
    });
});
