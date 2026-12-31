// @vitest-environment happy-dom
import { HttpResponseError } from '@inertiajs/core';
import { http, router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import DeploymentShow from '@/pages/Deployments/Show';
import ServerShow from '@/pages/Servers/Show';
import SiteShow from '@/pages/Sites/Show';
import SitesIndex from '@/pages/Sites/Index';
import AgentsIndex from '@/pages/Agents/Index';
import Audit from '@/pages/Audit/Index';
import ErrorPage from '@/pages/Error';
import Authorize from '@/pages/OAuth/Authorize';
import Notifications from '@/pages/Notifications/Index';
import { DeployDialog, previewDeploy } from './deploy/DeployDialog';
import { RepositoryPicker } from './SiteSource';
import { guideHref } from '@/lib/guides';
import { siteTabAt } from '@/lib/siteParts';
import { siteDetail } from '@/lib/siteTesting';
import type { SiteShowPageProps } from '@/types/pages';
import { pick } from './pickerTesting';

const startPoll = vi.hoisted(() => vi.fn());
const page = vi.hoisted(() => ({
    url: '/notifications',
    flash: {} as { secret?: string; token?: string },
    props: {
        auth: { user: { name: 'Ada' } },
        team: { id: 'active' },
        teams: [{ id: 'active', name: 'Team', role: 'admin' }],
    },
}));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => page,
    usePoll: () => ({ start: startPoll, stop: vi.fn() }),
}));

let root: Root;
beforeEach(() => {
    startPoll.mockClear();
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    vi.useRealTimers();
    page.flash = {};
    page.url = '/notifications';
    localStorage.clear();
    history.replaceState(null, '', '/');
});

function click(label: string) {
    const button = Array.from(document.querySelectorAll('button')).find((item) => item.textContent?.trim() === label);
    act(() => button!.click());
}

it('keeps a webhook secret in the card across polls until dismissed and accepts a rotation', () => {
    function render(secret?: string) {
        page.flash = { secret };
        act(() =>
            root.render(<Notifications channels={[]} event_types={[]} deliveries={[]} channel_types={[]} can_manage />),
        );
    }
    render();
    render('first-secret');
    render();
    expect(document.body.textContent).toContain('first-secret');
    click('I have copied it');
    render();
    expect(document.body.textContent).not.toContain('first-secret');
    render('rotated-secret');
    expect(document.body.textContent).toContain('rotated-secret');
    click('I have copied it');
    expect(document.querySelector('#secret-title')).toBeNull();
    expect(localStorage.length).toBe(0);
});

it('says that email gets nothing without a mail server, in the list and in the form', () => {
    const show = (ready: boolean) =>
        act(() =>
            root.render(
                <Notifications
                    key={String(ready)}
                    channels={[
                        {
                            id: 1,
                            type: 'email',
                            name: 'On call',
                            target: 'oncall@example.com',
                            events: ['site_down'],
                            created_at: '2026-12-22T01:00:00Z',
                            last_delivery: null,
                        },
                    ]}
                    event_types={[]}
                    deliveries={[]}
                    channel_types={[]}
                    mail_ready={ready}
                    can_manage
                />,
            ),
        );
    show(false);
    expect(document.body.textContent).toContain('Needs a mail server');
    expect(document.querySelector('a[href$="docs/mail.md"]')).not.toBeNull();
    show(true);
    expect(document.body.textContent).not.toContain('Needs a mail server');
    expect(document.querySelector('a[href$="docs/mail.md"]')).toBeNull();
});

it('shows a channel of a kind that only a newer version knows, and offers only to delete it', () => {
    const channel = { name: 'Rooms', target: 'ops', events: [], created_at: '2026-12-22T01:00:00Z' };
    const show = (type: 'slack' | 'unknown') =>
        act(() =>
            root.render(
                <Notifications
                    key={type}
                    channels={[{ ...channel, id: 1, type, last_delivery: null }]}
                    event_types={[]}
                    deliveries={[]}
                    channel_types={[]}
                    can_manage
                />,
            ),
        );
    show('slack');
    expect(document.body.textContent).toContain('Send test');
    show('unknown');
    expect(document.body.textContent).toContain('Unknown');
    expect(document.body.textContent).not.toContain('Send test');
    act(() => document.querySelector<HTMLElement>('[aria-label="More actions for Rooms"]')!.click());
    const items = [...document.querySelectorAll('[role=menuitem]')].map((item) => item.textContent);
    expect(items).toEqual(['Delete']);
    act(() => document.querySelector<HTMLElement>('[role=menuitem]')!.click());
    const question = document.querySelector('dialog[open]')!.textContent;
    expect(question).toContain('Its settings go too');
    expect(question).toContain('only a newer version of Sokmo can add this kind again');
    expect(question).not.toContain('any time');
});

it('opens the agents page with a token of an unknown scope', () => {
    page.url = '/agents';
    const token = { id: 'a', name: 'ci', sites: null, created_at: '2026-12-21T10:00:00Z', calls_per_day: [] };
    act(() =>
        root.render(
            <AgentsIndex
                grants={[]}
                tokens={[{ ...token, scope: 'unknown' }]}
                sites={[]}
                tools={[]}
                mcp_url="https://panel.test/mcp"
                can_manage
            />,
        ),
    );
    expect(document.body.textContent).toContain('ci');
    expect(document.body.textContent).toContain('unknown');
});

it('remembers only the MCP client tab when a new token is shown', () => {
    page.url = '/agents';
    page.flash = { token: 'one-time-token' };
    const agents = (
        <AgentsIndex grants={[]} tokens={[]} sites={[]} tools={[]} mcp_url="https://panel.test/mcp" can_manage />
    );
    act(() => root.render(agents));
    expect(document.body.textContent).toContain('one-time-token');
    click('Codex');
    expect(localStorage.getItem('sokmo:mcp-client')).toBe('codex');
    expect(localStorage.length).toBe(1);
    act(() => root.render(null));
    page.flash = {};
    act(() => root.render(agents));
    expect(document.querySelector('[role=tab][aria-selected=true]')?.textContent).toBe('Codex');
    expect(document.body.textContent).not.toContain('one-time-token');
});

it('limits a new token to the chosen sites and shows what each token reaches', () => {
    vi.useFakeTimers({ now: new Date('2026-12-21T12:00:00Z'), toFake: ['Date'] });
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    page.url = '/agents';
    const token = {
        scope: 'read' as const,
        created_at: '2026-12-21T10:00:00Z',
        calls_per_day: [{ date: '2026-12-21', count: 2 }],
    };
    const sites = [
        { id: 'one', domain: 'shop.example.com' },
        { id: 'two', domain: 'blog.example.com' },
    ];
    act(() =>
        root.render(
            <AgentsIndex
                grants={[]}
                tokens={[
                    { ...token, id: 'a', name: 'ci', sites: ['shop.example.com'] },
                    { ...token, id: 'b', name: 'old', sites: [] },
                ]}
                sites={sites}
                tools={[]}
                mcp_url="https://panel.test/mcp"
                can_manage
            />,
        ),
    );
    expect(document.body.textContent).toContain('shop.example.com');
    expect(document.body.textContent).toContain('No sites left');
    expect(document.querySelector('[aria-label^="Calls per day by ci"]')?.getAttribute('aria-valuetext')).toContain(
        '21 Dec, 2',
    );

    click('New token');
    const submit = () => act(() => document.querySelector<HTMLButtonElement>('button[type=submit]')!.click());
    const set = (element: HTMLInputElement, value: string) =>
        act(() => {
            Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(element, value);
            element.dispatchEvent(new Event('input', { bubbles: true }));
        });
    set(document.querySelector<HTMLInputElement>('form input')!, 'laptop');
    pick('Sites', 'Only chosen sites');
    submit();
    expect(document.body.textContent).toContain('Choose at least one site.');
    expect(post).not.toHaveBeenCalled();

    const [all, one, two] = document.querySelectorAll<HTMLInputElement>('input[type=checkbox]');
    const state = () => [all, one, two].map((box) => (box.indeterminate ? 'some' : box.checked));
    act(() => one.click());
    expect(state()).toEqual(['some', true, false]);
    act(() => all.click());
    expect(state()).toEqual([true, true, true]);
    act(() => all.click());
    expect(state()).toEqual([false, false, false]);
    act(() => two.click());
    expect(state()).toEqual(['some', false, true]);
    expect(document.body.textContent).not.toContain('Choose at least one site.');
    submit();
    expect(post.mock.calls[0][1]).toMatchObject({ name: 'laptop', sites: ['two'] });
});

it('keeps the Diary chart independent of results and resets pagination when filters change', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date(2026, 11, 21, 12));
    const get = vi.spyOn(router, 'get').mockImplementation(() => {});
    page.url = '/audit?actor=agent';
    const entry = {
        id: 7,
        actor_type: 'agent' as const,
        actor_name: 'Builder',
        action: 'site.deploy',
        target: 'shop',
        result: 'failed',
        created_at: '2026-12-21T10:00:00Z',
    };
    const activity = [{ date: '2026-12-21', total: 345, bad: 2 }];
    const next = '/audit?actor=agent&cursor=older';
    act(() => root.render(<Audit entries={[entry]} activity={activity} next_page={next} />));
    expect(document.body.textContent).toContain('345 entries');
    expect(document.body.textContent).not.toContain('days (UTC)');
    expect(document.querySelector('[aria-label^="Diary entries per day"]')?.getAttribute('aria-valuetext')).toContain(
        'Today',
    );
    click('Load older');
    expect(get).toHaveBeenCalledWith(
        next,
        {},
        expect.objectContaining({ only: ['entries', 'next_page'], preserveScroll: true, preserveUrl: true }),
    );
    click('Denied');
    const input = document.querySelector('input[type=search]')!;
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, 'old site');
        input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    await act(async () => {
        await vi.advanceTimersByTimeAsync(300);
    });
    expect(get).toHaveBeenLastCalledWith(
        '/audit',
        { actor: 'agent', result: 'denied', q: 'old site' },
        expect.objectContaining({ reset: ['entries'], replace: true }),
    );
    act(() => root.render(<Audit entries={[]} activity={activity} next_page={null} />));
    expect(document.body.textContent).toContain('Nothing matches');
    expect(document.body.textContent).not.toContain('Load older');
    click('Clear the filters');
    await act(async () => {
        await vi.advanceTimersByTimeAsync(1);
    });
    expect(get).toHaveBeenLastCalledWith('/audit', {}, expect.objectContaining({ reset: ['entries'] }));
});

it('names the backups that do not open in the Diary', () => {
    const names = ['shop.example.com of 3 Dec 2026 02:00 UTC', 'and 2 more'];
    const checked = {
        id: 1,
        actor_type: 'sokmo' as const,
        actor_name: 'Sokmo',
        action: 'backup.check',
        target: '12 old backups',
        created_at: '2026-12-25T10:00:00Z',
        result: 'failed',
        meta: { names },
    };
    act(() => root.render(<Audit entries={[checked]} activity={[]} next_page={null} />));
    act(() => document.querySelector<HTMLElement>('button[aria-expanded="false"][aria-controls]')!.click());
    expect(document.body.textContent).toContain('Backupsshop.example.com of 3 Dec 2026 02:00 UTC, and 2 more');
});

it('says in the diary what was asked for, without the colour of a warning', () => {
    const asked = {
        id: 1,
        actor_type: 'user' as const,
        actor_name: 'Alex',
        action: 'server.provision',
        target: 'web-1',
        created_at: '2026-12-25T10:00:00Z',
        result: 'queued',
        meta: null,
    };
    act(() => root.render(<Audit entries={[asked]} activity={[]} next_page={null} />));
    expect(document.body.textContent).toContain('asked to provision web-1.');
    expect(document.querySelector('[class*="attention"]')).toBeNull();
});

it('shows the request ID beside a server error', () => {
    act(() => root.render(<ErrorPage error={{ status: 500, message: 'Server error' }} request_id="req-123" />));
    expect(document.body.textContent).toContain('Error 500');
    expect(document.body.textContent).toContain('req-123');
});

it('lists every consent error even when the workspace selector is hidden', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    act(() =>
        root.render(
            <Authorize
                client_name="Client"
                nonce="abc"
                verified
                loopback={false}
                redirect_host="app.test"
                max_scope="read"
            />,
        ),
    );
    click('Allow');
    act(() => {
        post.mock.calls[0][2]!.onError?.({
            nonce: 'Expired request',
            team_id: 'Invalid workspace',
            scope: 'Invalid access',
        });
    });
    const alert = document.querySelector('[role=alert]');
    for (const text of ['Expired request', 'Invalid workspace', 'Invalid access'])
        expect(alert?.textContent).toContain(text);
});

it('uses the panel client for deployment previews and reports revoked access', async () => {
    const request = vi
        .spyOn(http.getClient(), 'request')
        .mockRejectedValue(new HttpResponseError('Forbidden', { status: 403, headers: {}, data: '' }));
    act(() => root.render(<DeployDialog />));
    await act(async () => previewDeploy('shop', 'abc', 41));
    expect(request).toHaveBeenCalledWith(
        expect.objectContaining({ method: 'get', url: '/sites/shop/deploy?sha=abc&release_id=41' }),
    );
    expect(document.body.textContent).toContain('no longer have deploy access');
});

it('retains GitHub rate-limit feedback through the panel client', async () => {
    vi.useFakeTimers();
    const request = vi
        .spyOn(http.getClient(), 'request')
        .mockRejectedValue(new HttpResponseError('Slow down', { status: 429, headers: {}, data: '' }));
    act(() => root.render(<RepositoryPicker choose={vi.fn()} />));
    await act(async () => {
        await vi.advanceTimersByTimeAsync(1);
    });
    expect(request).toHaveBeenCalledWith(expect.objectContaining({ method: 'get', url: '/sites/create/repositories' }));
    expect(document.body.textContent).toContain('There is no answer for now');
});

function renderSite(
    database: 'local' | 'server' | 'none',
    state: {
        release_unknown?: boolean;
        release_id?: number;
        removing?: boolean;
        removal_error?: string;
        environment_status?: 'pending' | 'applied';
        server_unreachable?: boolean;
        built_with?: string;
    } = {},
    databaseHost?: SiteShowPageProps['database_host'],
) {
    act(() =>
        root.render(
            <SiteShow
                tab={siteTabAt('shop', page.url) ?? 'overview'}
                answers_day={{
                    from: '2026-12-21T12:00:00Z',
                    at: '2026-12-22T11:30:00Z',
                    every: 3600,
                    since: null,
                    steps: [],
                    deploys: [],
                }}
                site={siteDetail({
                    ...state,
                    id: 'shop',
                    name: 'Store',
                    slug: 'shop',
                    base_dir: '/home/app/shop',
                    domain: 'shop.test',
                    runtime: 'go',
                    status: state.release_unknown ? 'down' : 'up',
                    port: 8101,
                })}
                can_manage
                can_deploy
                deployments={[]}
                daemons={[]}
                pulse={[]}
                releases_kept={0}
                rollback_target={null}
                uptime_days={[{ date: '2026-12-21', percent: 100 }]}
                latest_steps={[]}
                database_choice={database}
                database_host={databaseHost}
                ssh_access={{
                    user: 'app',
                    host: '192.0.2.1',
                    port: 22,
                    keys: [],
                    available: [],
                    agent: true,
                    shared_sites: database === 'server' ? ['blog.test'] : [],
                }}
            />,
        ),
    );
}

it('shows an unknown release until a failed deploy has a confirmed target', () => {
    page.url = '/sites/shop';
    renderSite('local', { release_unknown: true });
    expect(document.body.textContent).toContain('The live release is unknown.');
    expect(document.body.textContent).toContain('/home/app/shop/current');

    page.url = '/deployments/run';
    function show(release?: string, repeated = false, built_with?: string) {
        act(() =>
            root.render(
                <DeploymentShow
                    site={siteDetail({
                        id: 'shop',
                        name: 'Store',
                        slug: 'shop',
                        base_dir: '/home/app/shop',
                        domain: 'shop.test',
                        runtime: 'go',
                        status: 'down',
                        release_unknown: !release,
                        release_sha: release,
                        release_id: release === 'abc1234' ? 42 : 41,
                        repeated_releases: repeated ? [41, 42] : [],
                    })}
                    deployment={{
                        id: 'run',
                        sha: 'abc1234',
                        full_sha: 'abc1234'.padEnd(40, '0'),
                        release_id: 42,
                        previous_release_id: 41,
                        previous_sha: repeated ? 'abc1234' : 'def4567',
                        message: 'Update',
                        trigger: 'manual',
                        actor: 'Owner',
                        status: 'failed',
                        cause: null,
                        findings: null,
                        restored_healthy: null,
                        created_at: '2026-12-21T10:00:00Z',
                        built_with,
                    }}
                    steps={[]}
                    log={[]}
                    can_deploy
                />,
            ),
        );
        return document.querySelector('[aria-labelledby="steps-title"]')?.textContent;
    }
    expect(show()).toContain('live release unknown');
    expect(document.body.textContent).not.toContain('still serving');
    expect(show('abc1234')).toContain('abc1234live, but down');
    expect(show('def4567')).toContain('def4567live, but down');
    expect(show('abc1234', true)).toContain('abc1234 #42live, but down');
    expect(document.body.textContent).not.toMatch(/built with/i);
    show('abc1234', false, 'Go 1.27.1');
    expect(document.body.textContent).toContain('built with Go 1.27.1');
});

it('names the version of the live release beside the runtime, and only the runtime without one', () => {
    page.url = '/sites/shop';
    renderSite('local', { built_with: 'Go 1.27.1' });
    const chip = document.querySelector('[title="The live release was built with Go 1.27.1"]');
    expect(chip?.lastChild?.textContent).toBe('Go 1.27.1');
    // A version of another language never replaces the site's own.
    for (const built_with of [undefined, 'PHP 8.5.14']) {
        renderSite('local', { built_with });
        expect(document.querySelector('[title^="The live release was built"]')).toBeNull();
        expect(document.body.textContent).not.toContain('8.5.14');
    }
});

it('labels uptime in UTC and keeps the recorded calendar date', () => {
    page.url = '/sites/shop';
    renderSite('local', { release_id: 1 });
    const chart = document.querySelector('[aria-label^="Daily uptime"]');
    expect(chart?.getAttribute('aria-label')).toContain('UTC');
    expect(chart?.getAttribute('aria-valuetext')).toContain('21 Dec');
});

it('polls while the environment badge is visible and clears it on completion', () => {
    page.url = '/sites/shop';
    renderSite('local', { environment_status: 'pending' });
    expect(document.body.textContent).toContain('Environment pending');
    expect(startPoll).toHaveBeenCalled();
    renderSite('local', { environment_status: 'applied' });
    expect(document.body.textContent).not.toContain('Environment pending');
});

it('polls during removal and requires fresh confirmation after a failed deletion', () => {
    page.url = '/sites/shop';
    renderSite('server', { removing: true });
    expect(document.body.textContent).toContain('Removing…');
    expect(document.body.textContent).not.toContain('Delete site');
    expect(startPoll).toHaveBeenCalled();
    renderSite('server', { removal_error: 'Could not revoke database access.' });
    expect(document.body.textContent).toContain('Could not revoke database access.');
    click('Retry deletion');
    const dialog = document.querySelector('dialog[open]')!;
    expect(dialog.querySelector<HTMLInputElement>('input[type=checkbox]')!.checked).toBe(false);
    const submit = dialog.querySelector<HTMLButtonElement>('button[type=submit]')!;
    act(() => submit.click());
    expect(submit.disabled).toBe(true);
});

const listedSite = {
    id: 'shop',
    name: 'Store',
    domain: 'shop.test',
    runtime: 'go',
    status: 'up',
    project_id: 'p',
    server_id: 'web',
    server_name: 'web',
    repository: 'team/shop',
} as const;

function sortButton(label: string) {
    return Array.from(document.querySelectorAll<HTMLButtonElement>('thead button')).find(
        (button) => button.textContent === label,
    )!;
}

const sorted = () =>
    Array.from(document.querySelectorAll('[aria-sort]'), (head) => [head.textContent, head.getAttribute('aria-sort')]);

const rowNames = () =>
    Array.from(document.querySelectorAll('tbody tr'), (row) => row.querySelector('th a')?.textContent);

it('uses the saved Sites sort only without a URL sort and remembers explicit choices', () => {
    function open(url: string) {
        page.url = url;
        history.replaceState(null, '', url);
        act(() => root.render(<SitesIndex key={url} sites={[listedSite]} />));
        return sorted();
    }
    localStorage.setItem('sokmo:sites-sort', '-response');
    expect(open('/sites')).toEqual([['Response', 'descending']]);
    expect(open('/sites?sort=problems')).toEqual([]);
    expect(open('/sites?sort=name&status=up')).toEqual([['Site', 'ascending']]);
    expect(localStorage.getItem('sokmo:sites-sort')).toBe('-response');
    for (const [search, saved] of [
        ['deploy', 'deploy'],
        ['-deploy', '-deploy'],
        ['problems', null],
    ]) {
        click('Last deploy');
        expect(location.search).toBe(`?sort=${search}&status=up`);
        expect(localStorage.getItem('sokmo:sites-sort')).toBe(saved);
    }
    expect(localStorage.length).toBe(0);
});

it('sorts sites by number inside names, keeps sites without a value last and goes back to problems first', () => {
    page.url = '/sites';
    const site = (name: string, response_ms: number | null, status: 'up' | 'down' = 'up') => ({
        ...listedSite,
        id: name,
        name,
        response_ms: response_ms ?? undefined,
        status,
    });
    const sites = [site('site 10', 80), site('site 9', null), site('site 2', 300), site('site 11', 80, 'down')];
    act(() => root.render(<SitesIndex sites={sites} />));
    const own = ['site 11', 'site 2', 'site 9', 'site 10'];
    expect(rowNames()).toEqual(own);

    click('Site');
    expect(rowNames()).toEqual(['site 2', 'site 9', 'site 10', 'site 11']);
    click('Site');
    expect(rowNames()).toEqual(['site 11', 'site 10', 'site 9', 'site 2']);

    click('Response');
    expect(rowNames()).toEqual(['site 11', 'site 10', 'site 2', 'site 9']);
    expect(sorted()).toEqual([['Response', 'ascending']]);
    click('Response');
    expect(rowNames()).toEqual(['site 2', 'site 11', 'site 10', 'site 9']);
    click('Response');
    expect(rowNames()).toEqual(own);
    expect(sorted()).toEqual([]);
});

it('says what the next press of a column does', () => {
    page.url = '/sites';
    act(() => root.render(<SitesIndex sites={[listedSite]} />));
    const button = sortButton('Response');
    const tip = () => document.querySelector('[role=tooltip]')?.textContent;
    act(() => button.focus());
    expect(tip()).toBe('Sort ascending');
    act(() => button.click());
    expect(tip()).toBe('Sort descending');
    act(() => button.click());
    expect(tip()).toBe('Go back to problems first');
    act(() => button.click());
});

it('polls the list for removing sites and shows the outcome', () => {
    page.url = '/sites';
    act(() => root.render(<SitesIndex sites={[{ ...listedSite, removing: true }]} />));
    expect(document.body.textContent).toContain('Removing…');
    expect(startPoll).toHaveBeenCalled();
    act(() => root.render(<SitesIndex sites={[{ ...listedSite, removal_error: 'SSH failed' }]} />));
    expect(document.body.textContent).toContain('Deletion failed');
    expect(document.body.textContent).toContain('SSH failed');
    act(() => root.render(<SitesIndex sites={[]} />));
    expect(document.body.textContent).not.toContain('Store');
});

function type(input: HTMLInputElement, value: string) {
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, value);
        input.dispatchEvent(new Event('input', { bubbles: true }));
    });
}

function renderServer(unreachable: boolean, sites: number) {
    page.url = '/servers/web';
    act(() =>
        root.render(
            <ServerShow
                server={{
                    id: 'web',
                    name: 'web-1',
                    project_id: 'p',
                    ip_address: '192.0.2.1',
                    ssh_port: 22,
                    ssh_user: 'sokmo',
                    console_access: false,
                    switching_agent: false,
                    agent_error: null,
                    tuning_error: null,
                    reboot_window: false,
                    postgres_restart_pending: false,
                    provider: 'custom',
                    role: 'app_database',
                    size_label: null,
                    status: 'ready',
                    provision_step: 8,
                    provision_started: true,
                    host_key_fingerprint: 'SHA256:abc',
                    unreachable_since: unreachable ? '2026-12-22T04:00:00Z' : undefined,
                    metrics_error: unreachable ? 'SSH timed out' : undefined,
                    created_at: '2026-12-01T00:00:00Z',
                }}
                steps={[]}
                sites={Array.from({ length: sites }, (_, i) => ({
                    id: `s${i}`,
                    name: `Site ${i}`,
                    domain: `site-${i}.test`,
                    runtime: 'rust' as const,
                    status: 'down' as const,
                }))}
                databases={[]}
                can_manage
            />,
        ),
    );
}

it('takes an unreachable server off with its sites only after its exact name', () => {
    const remove = vi.spyOn(router, 'delete').mockImplementation(() => {});
    renderServer(true, 7);
    click('Remove server');
    const dialog = document.querySelector('dialog[open]')!;
    expect(dialog.textContent).toContain('The machine is left as it is');
    expect(dialog.textContent).toContain('7 sites with all history');
    expect(dialog.textContent).toContain('site-2.test and 4 others');
    expect(dialog.textContent).not.toContain('site-3.test');
    const submit = dialog.querySelector<HTMLButtonElement>('button[type=submit]')!;
    act(() => submit.click());
    expect(remove).not.toHaveBeenCalled();
    const input = dialog.querySelector<HTMLInputElement>('input')!;
    type(input, 'web');
    expect(submit.disabled).toBe(true);
    type(input, 'web-1');
    act(() => submit.click());
    expect(remove).toHaveBeenCalledWith(
        '/servers/web',
        expect.objectContaining({ data: { confirmation: 'web-1', logins: [] } }),
    );
});

it('keeps a reachable server while it has sites', () => {
    renderServer(false, 1);
    const button = Array.from(document.querySelectorAll('button')).find((item) => item.textContent === 'Remove server');
    expect(button!.disabled).toBe(true);
    expect(document.body.textContent).toContain('Move or remove its site first.');
});

it('says what stays when a site or its database server does not answer', () => {
    page.url = '/sites/shop/settings';
    history.replaceState(null, '', page.url);
    renderSite('local', { server_unreachable: true });
    click('Delete site');
    let dialog = document.querySelector('dialog[open]')!;
    expect(dialog.textContent).toContain('Left on web-1The site and its files, if the server still runs');
    expect(dialog.querySelector('input[type=checkbox]')).toBeNull();
    expect(dialog.textContent).not.toContain('it stops working');
    const host = { id: 'db', name: 'db-1', database: 'site_1', network: 'private' as const, restart_required: false };
    act(() => root.unmount());
    root = createRoot(document.body.appendChild(document.createElement('div')));
    renderSite('server', { server_unreachable: true }, { ...host, unreachable: false });
    click('Delete site');
    dialog = document.querySelector('dialog[open]')!;
    expect(dialog.textContent).toContain('The site still answers. The server probably runs, and only SSH is blocked.');
    expect(dialog.textContent).toContain('Its database login on db-1. If the site still runs, it stops working.');
    act(() => root.unmount());
    root = createRoot(document.body.appendChild(document.createElement('div')));
    renderSite('server', {}, { ...host, unreachable: true });
    click('Delete site');
    dialog = document.querySelector('dialog[open]')!;
    expect(dialog.textContent).toContain('Its database on db-1, which does not answer now');
    expect(dialog.textContent).toContain('/home/app/shop');
    expect(dialog.querySelector('input[type=checkbox]')).toBeNull();
});

it.each(['local', 'server', 'none'] as const)('confirms and retries site deletion with a %s database', (database) => {
    page.url = '/sites/shop/settings';
    history.replaceState(null, '', page.url);
    const remove = vi.spyOn(router, 'delete').mockImplementation(() => {});
    vi.spyOn(router, 'reload').mockImplementation((options) => options?.onFinish?.({} as never));
    renderSite(database);
    click('Delete site');
    const dialog = document.querySelector('dialog[open]')!;
    expect(dialog.textContent).toContain('/home/app/shop');
    expect(dialog.textContent).toContain(
        database === 'server' ? 'shared with blog.test' : 'The Linux user app/home/app',
    );
    const checkbox = dialog.querySelector<HTMLInputElement>('input[type=checkbox]');
    if (database === 'none') {
        expect(checkbox).toBeNull();
    } else {
        expect(checkbox!.checked).toBe(false);
        expect(dialog.textContent).toContain('Also delete the database');
        expect(dialog.textContent).toContain('with its login switched off');
        act(() => checkbox!.click());
        expect(dialog.textContent).toContain('Its database and database user');
        expect(dialog.textContent).not.toContain('with its login switched off');
    }
    const submit = dialog.querySelector<HTMLButtonElement>('button[type=submit]')!;
    act(() => submit.click());
    expect(remove).not.toHaveBeenCalled();
    expect(dialog.textContent).toContain('cannot be undone');
    const input = dialog.querySelector<HTMLInputElement>('input')!;
    function type(value: string) {
        act(() => {
            Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, value);
            input.dispatchEvent(new Event('input', { bubbles: true }));
        });
    }
    type('store');
    expect(submit.disabled).toBe(true);
    type('Store');
    expect(submit.disabled).toBe(false);
    act(() => submit.click());
    expect(remove).toHaveBeenCalledWith(
        '/sites/shop',
        expect.objectContaining({
            data: {
                confirmation: 'Store',
                drop_database: database !== 'none',
                forget: false,
                logins: [],
                ...(database !== 'none' && { database_copies: [] }),
            },
        }),
    );
    const visit = remove.mock.calls[0][1]!;
    act(() => {
        visit.onStart?.({} as never);
    });
    expect(input.disabled && submit.disabled).toBe(true);
    expect(dialog.querySelector('[role=status]')?.textContent).toContain('Removing');
    act(() => {
        visit.onError?.({ confirmation: 'Agent unavailable' });
        visit.onFinish?.({} as never);
    });
    expect(dialog.querySelector('[role=alert]')?.textContent).toContain('Agent unavailable');
    expect(submit.textContent).toContain('Retry deletion');
    act(() => submit.click());
    expect(remove).toHaveBeenCalledTimes(2);
});

it('names the changed keys and restart outcome in the Diary', () => {
    page.url = '/audit';
    const entry = {
        actor_type: 'sokmo' as const,
        actor_name: 'Sokmo',
        action: 'env.update',
        target: 'shop.test',
        created_at: '2026-12-22T10:00:00Z',
    };
    act(() =>
        root.render(
            <Audit
                entries={[
                    { ...entry, id: 2, result: 'failed', meta: { key: 'APP_ENV, REGION', restarted: true } },
                    { ...entry, id: 1, result: 'succeeded', meta: { key: 'APP_ENV', restarted: false } },
                ]}
                activity={[]}
                next_page={null}
            />,
        ),
    );
    expect(document.body.textContent).toContain(
        'restarted shop.test with APP_ENV, REGION, but the health check failed',
    );
    expect(document.body.textContent).toContain('saved APP_ENV on shop.test without restarting');
});

it('does not say in the Diary that a server already took a key off', () => {
    page.url = '/audit';
    const entry = {
        actor_type: 'user' as const,
        actor_name: 'Ada',
        target: 'shop.test',
        created_at: '2026-12-21T10:00:00Z',
        result: 'succeeded',
        meta: { key: 'Laptop' },
    };
    act(() =>
        root.render(
            <Audit
                entries={[
                    { ...entry, id: 3, action: 'ssh_key.delete' },
                    { ...entry, id: 2, action: 'ssh_access.revoke' },
                    { ...entry, id: 1, action: 'ssh_key.delete', result: 'failed' },
                ]}
                activity={[]}
                next_page={null}
            />,
        ),
    );
    const text = document.body.textContent;
    expect(text).toContain('asked to take the SSH key Laptop off shop.test.');
    expect(text).toContain('asked to revoke SSH access to shop.test');
    expect(text).toContain('couldn’t remove the SSH key Laptop from shop.test.');
});

it('shows the domain and database outcome in the Diary after site removal', () => {
    page.url = '/audit';
    const entry = {
        actor_type: 'user' as const,
        actor_name: 'Ada',
        action: 'site.delete',
        result: 'succeeded',
        created_at: '2026-12-21T10:00:00Z',
    };
    act(() =>
        root.render(
            <Audit
                entries={[
                    {
                        ...entry,
                        id: 5,
                        target: 'store.test',
                        meta: { database: 'dropped', names: ['store', 'store_2'] },
                    },
                    { ...entry, id: 4, target: 'shop.test', meta: { database: 'dropped' } },
                    { ...entry, id: 3, target: 'blog.test', meta: { database: 'kept' } },
                    { ...entry, id: 2, target: 'docs.test', meta: { database: 'none', number_taken: true } },
                    { ...entry, id: 1, target: 'wiki.test', meta: { database: 'gone' } },
                ]}
                activity={[]}
                next_page={null}
            />,
        ),
    );
    expect(document.body.textContent).toContain('store.test and deleted its databases store and store_2.');
    expect(document.body.textContent).toContain('shop.test and deleted its database and role');
    expect(document.body.textContent).toContain('blog.test and kept its database with access revoked');
    expect(document.body.textContent).toContain('wiki.test. Its database was already gone from the server.');
    expect(document.body.textContent).toContain(
        'docs.test from the panel. It was not on its server, so nothing was removed there.',
    );
});

it('shows a waiting GitHub deploy and the reason it gave up in the Diary', () => {
    page.url = '/audit';
    const entry = {
        actor_type: 'github' as const,
        actor_name: 'GitHub',
        action: 'deploy',
        target: 'shop.test',
        created_at: '2026-12-22T10:00:00Z',
    };
    act(() =>
        root.render(
            <Audit
                entries={[
                    { ...entry, id: 2, result: 'failed', meta: { reason: 'The site stayed busy.' } },
                    { ...entry, id: 1, result: 'waiting' },
                ]}
                activity={[]}
                next_page={null}
            />,
        ),
    );
    expect(document.body.textContent).toContain('is waiting to deploy to shop.test');
    expect(document.body.textContent).toContain('tried to deploy shop.test');
    act(() => document.querySelector<HTMLButtonElement>('[aria-controls="diary-2-details"]')!.click());
    expect(document.body.textContent).toContain('The site stayed busy.');
});

it('says in the Diary what the server wrote about Protection, and only a main domain is called one', () => {
    page.url = '/audit';
    const entry = {
        actor_type: 'user' as const,
        actor_name: 'Ada',
        target: 'shop.test',
        result: 'succeeded',
        created_at: '2026-12-22T10:00:00Z',
    };
    act(() =>
        root.render(
            <Audit
                entries={[
                    {
                        ...entry,
                        id: 3,
                        action: 'site.protection.allow',
                        meta: { words: 'let /profile/photo of shop.test take scripts.' },
                    },
                    { ...entry, id: 2, action: 'site.main_domain', meta: { from: 'old.test', to: 'shop.test' } },
                    { ...entry, id: 1, action: 'site.other', meta: { from: 'watch', to: 'on' } },
                ]}
                activity={[]}
                next_page={null}
            />,
        ),
    );
    const words = document.body.textContent;
    expect(words).toContain('let /profile/photo of shop.test take scripts.');
    expect(words).toContain('changed the main domain from old.test to shop.test.');
    expect(words).not.toContain('from watch to on');
});

it.each([true, false])('says that a token expired while the page is open, with room for a table: %s', (matches) => {
    vi.useFakeTimers({ now: Date.parse('2026-12-21T10:00:00Z'), toFake: ['Date'] });
    vi.stubGlobal('matchMedia', () => ({ matches, addEventListener() {}, removeEventListener() {} }));
    page.url = '/agents';
    const token = {
        id: 'a',
        name: 'ci',
        scope: 'read' as const,
        sites: null,
        created_at: '2026-12-20T10:00:00Z',
        last_used_at: '2026-12-21T09:30:00Z',
        expires_at: '2026-12-21T10:30:00Z',
        calls_per_day: [],
    };
    const none = { grants: [], sites: [], tools: [], mcp_url: 'https://panel.test/mcp' };
    act(() => root.render(<AgentsIndex {...none} tokens={[token]} can_manage={false} />));
    const recent = () => document.querySelector('[aria-label="Recent activity"]') !== null;
    expect(document.body.textContent).not.toContain('Expired ');
    expect(recent()).toBe(matches);
    vi.setSystemTime(Date.parse('2026-12-21T10:31:00Z'));
    act(() => void document.dispatchEvent(new Event('visibilitychange')));
    expect(document.body.textContent).toContain('Expired ');
    expect(recent()).toBe(false);
});

it('shows how to connect an AI client only to who may do it', () => {
    const guide = (can_manage: boolean) => {
        const none = { grants: [], tokens: [], sites: [], tools: [], mcp_url: 'https://panel.test/mcp' };
        act(() => root.render(<AgentsIndex {...none} can_manage={can_manage} />));
        return document.querySelector('a[href^="https://sokmo.io/docs/"]')?.getAttribute('href');
    };
    expect(guide(true)).toBe(guideHref('ai-clients'));
    expect(guide(false)).toBeUndefined();
});

it('shows how the test of this person went, whatever else goes out meanwhile, and stops waiting', () => {
    vi.useFakeTimers();
    let asked = 0;
    const post = vi
        .spyOn(router, 'post')
        .mockImplementation((_url, _data, options) =>
            options?.onSuccess?.({ flash: { test_delivery: asked } } as never),
        );
    const at = '2026-12-22T01:00:00Z';
    const sent = (id: number, event: string, status: 'pending' | 'sent' | 'failed' = 'sent') => ({
        id,
        event,
        channel_id: 1,
        channel_name: 'On call',
        channel_type: 'slack' as const,
        title: event,
        status,
        attempts: 1,
        created_at: at,
    });
    const channel = {
        id: 1,
        type: 'slack' as const,
        name: 'On call',
        target: 'hooks.slack.com',
        events: ['site_down'],
        created_at: at,
    };
    const show = (deliveries: ReturnType<typeof sent>[], last = deliveries[0]) =>
        act(() =>
            root.render(
                <Notifications
                    channels={[{ ...channel, last_delivery: last }]}
                    event_types={[]}
                    deliveries={deliveries}
                    channel_types={[]}
                    can_manage
                />,
            ),
        );
    const card = () => document.querySelector('[aria-live="polite"].flex-col')!.textContent;
    const old = sent(4, 'test');
    show([old]);
    asked = 6;
    click('Send test');
    // Somebody else tested the channel a moment before.
    show([sent(6, 'test', 'pending'), sent(5, 'test'), old]);
    act(() => void vi.advanceTimersByTime(1_000));
    expect(card()).toContain('The test is on its way.');
    show([sent(7, 'site_down'), sent(6, 'test', 'failed'), sent(5, 'test'), old]);
    act(() => void vi.advanceTimersByTime(1_000));
    expect(card()).toMatch(/^Test.*Failed/);

    // The list of the team holds only the newest, and the channel still knows its own last one.
    show([sent(40, 'site_down')], sent(6, 'test', 'failed'));
    expect(card()).toMatch(/^Test.*Failed/);

    // The queue stands still: the line says so instead of waiting for an answer.
    asked = 41;
    click('Send test');
    show([sent(41, 'test', 'pending')]);
    act(() => void vi.advanceTimersByTime(60_000));
    act(() => void vi.advanceTimersByTime(1_000));
    expect(card()).toMatch(/^Test/);
    expect(card()).not.toContain('Waiting for');
    post.mockRestore();
    vi.useRealTimers();
});
