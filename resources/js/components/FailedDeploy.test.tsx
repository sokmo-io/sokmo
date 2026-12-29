// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { DeployDialog, previewDeploy } from '@/components/deploy/DeployDialog';
import { LatestDeploys } from '@/components/project/Side';
import DeploymentsIndex from '@/pages/Deployments/Index';
import DeploymentShow from '@/pages/Deployments/Show';
import SiteShow from '@/pages/Sites/Show';
import type { DeploymentStep, FailedBuild } from '@/types/models';
import type { SiteShowPageProps } from '@/types/pages';

const mock = vi.hoisted(() => ({
    post: vi.fn(),
    delete: vi.fn(),
    on: () => () => {},
    start: vi.fn(),
    stop: vi.fn(),
}));
const panelJson = vi.hoisted(() => vi.fn());
vi.mock('@/lib/panelHttp', () => ({ panelJson, responseStatus: () => 502 }));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: mock,
    usePage: () => ({
        url: location.pathname + location.search,
        flash: {},
        props: { team: { id: 'acme' }, teams: [{ id: 'acme', name: 'Acme', role: 'owner' }] },
    }),
    usePoll: () => mock,
    useForm: (data: object) => ({ data, errors: {} }),
}));

const t = '2026-12-21T10:00:00Z';
const site = {
    id: 'shop',
    name: 'shop',
    slug: 'shop',
    base_dir: '/home/app/shop',
    domain: 'shop.example.com',
    runtime: 'rust',
    status: 'down',
    release_id: 2,
    release_sha: 'e19c3f4',
} as const;
const steps: DeploymentStep[] = [
    { position: 1, key: 'download', label: 'Download the release', status: 'ok', duration_ms: 1200 },
    { position: 2, key: 'health_check', label: 'Check the site is up', status: 'failed', duration_ms: 900 },
];
const deployment = {
    id: 'run',
    release_id: 2,
    sha: 'e19c3f4',
    message: 'Cache the cart',
    trigger: 'push',
    actor: 'GitHub',
    status: 'failed',
    cause: 'app',
    findings: null,
    restored_healthy: null,
    created_at: t,
} as const;
const build = (id: number): FailedBuild => ({
    site: { id: `site-${id}`, name: `site-${id}` },
    sha: 'a1b2c3d',
    message: 'Add gift cards',
    reason: 'failed',
    url: `https://github.com/acme/shop/actions/runs/${id}`,
    failed_at: t,
    live_sha: id === 1 ? null : 'b7e21d0',
    live_unknown: false,
});

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.clearAllMocks();
    panelJson.mockReset();
    panelJson.mockRejectedValue(new Error('offline'));
    history.replaceState(null, '', '/sites/shop');
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

function showSite(props: Partial<SiteShowPageProps> = {}) {
    act(() =>
        root.render(
            <SiteShow
                tab="overview"
                site={{ ...site }}
                deployments={[deployment]}
                latest_steps={steps}
                daemons={[]}
                pulse={[]}
                uptime_days={[]}
                answers_day={{ from: t, at: t, every: 3600, since: null, steps: [], deploys: [] }}
                releases_kept={2}
                rollback_target={{ release_id: 1, live_id: 2, sha: 'b7e21d0ffff', message: 'Before' }}
                can_manage
                can_deploy
                {...props}
            />,
        ),
    );
}
const buttons = () => Array.from(document.querySelectorAll<HTMLElement>('button, a'));
const named = (label: string) => buttons().find((item) => item.textContent?.trim() === label);
const primary = () =>
    buttons()
        .filter((item) => item.className.includes('bg-accent '))
        .map((item) => item.textContent?.trim());
const openDialog = () => document.querySelector('dialog[open]')?.textContent ?? '';

it('says on every tab that the repository is out of reach', () => {
    const lost = { ...site, status: 'up', repository: 'acme/shop' } as const;
    for (const tab of ['overview', 'backups'] as const) {
        showSite({ tab, site: { ...lost, repository_lost: true } });
        expect(document.body.textContent).toContain('Sokmo can no longer reach acme/shop on GitHub');
        expect(named('GitHub connection')?.getAttribute('href')).toBe('/github');
    }
    // The page behind the button is for owners and admins.
    showSite({ site: { ...lost, repository_lost: true }, can_manage: false });
    expect(document.body.textContent).toContain('Ask an owner or admin');
    expect(named('GitHub connection')).toBeUndefined();
    showSite({ site: { ...lost, repository_lost: false } });
    expect(document.body.textContent).not.toContain('can no longer reach');
});

it('tells a release that a person picked from the one that Deploy now offers', async () => {
    const plan = { name: 'shop', site: 'shop.example.com', server: 'web-1', branch: 'main', sha: 'a'.repeat(40) };
    act(() => root.render(<DeployDialog />));
    for (const [release, chosen] of [
        [undefined, false],
        [41, true],
    ] as const) {
        panelJson.mockResolvedValue({ ...plan, message: 'Cart', release_id: 41, live_id: 2, live_sha: 'b7e21d0' });
        await act(async () => previewDeploy('shop', undefined, release));
        await act(async () => named('Deploy now')!.click());
        expect(mock.post.mock.lastCall?.[1]).toMatchObject({ release_id: 41, chosen, branch: 'main' });
        act(() => {
            mock.post.mock.lastCall?.[2].onFinish();
            mock.post.mock.lastCall?.[2].onSuccess();
        });
    }
});

it('says calmly that a site answers again, since when it was down and how often', () => {
    const outage = { id: 9, kind: 'site', name: 'shop', url: '/', since: t, reacted_at: t } as const;
    showSite({
        site: { ...site, status: 'up' },
        outage: { ...outage, reacted_by: 'Jo', answers_since: t, times: 3 },
    });
    expect(document.querySelector('[role="alert"]')).toBeNull();
    const banner = document.querySelector('[role="status"]')?.textContent;
    expect(banner).toContain('This site answers again.');
    expect(banner).toContain('Making sure that it stays.');
    expect(banner).toContain('3 times so far');
    expect(banner).toContain('Jo is on it');
});

it('does not say that a site answers again when nobody checks it any more', () => {
    showSite({
        site: { ...site, status: 'unchecked' },
        outage: {
            id: 9,
            kind: 'site',
            name: 'shop',
            url: '/',
            since: t,
            answers_since: t,
            unchecked: true,
            reacted_at: null,
            reacted_by: null,
        },
    });
    expect(document.body.textContent).not.toContain('answers again');
    expect(document.body.textContent).not.toContain('This site is down.');
});

it('has one banner and one primary button on the page of a site that is down', async () => {
    showSite({
        outage: { id: 9, kind: 'site', name: 'shop', url: '/', since: t, reacted_at: null, reacted_by: null },
    });
    expect(document.querySelectorAll('[role="alert"]')).toHaveLength(1);
    expect(document.querySelector('[role="alert"] b')?.textContent).toBe('This site is down.');
    expect(primary()).toEqual(['Roll back to b7e21d0']);
    expect(document.querySelector('[role="alert"] [aria-label="I am on it: shop"]')).not.toBeNull();

    await act(async () => named('Roll back to b7e21d0')!.click());
    expect(openDialog()).toContain('Roll shop back?');
    expect(openDialog()).toContain('Comes back');
    // Without an answer it says what is always so.
    expect(openDialog()).toContain('The database with its migrations and data, and the environment');
    expect(mock.post).not.toHaveBeenCalled();
});

it('says in the rollback dialog what goes away and what stays', async () => {
    panelJson.mockResolvedValue({
        commits: 6,
        titles: ['Ship gift cards'],
        deploys: 1,
        migrations: { names: ['create_gift_cards'], count: 1 },
        keys: ['GIFT_CARD_KEY'],
        more_keys: 0,
        php: [],
    });
    showSite({ site: { ...site, repository } });
    expect(document.querySelector('button a')).toBeNull();
    await act(async () => named('Roll back to b7e21d0')!.click());
    expect(document.querySelector('dialog a[href="https://github.com/acme/shop/commit/b7e21d0ffff"]')).not.toBeNull();
    expect(panelJson).toHaveBeenCalledWith(expect.objectContaining({ url: '/sites/shop/rollback' }));
    expect(openDialog()).toContain('6 commitsShip gift cards');
    expect(openDialog()).toContain('1 migration: create_gift_cards');
    expect(openDialog()).toContain('1 environment key: GIFT_CARD_KEY');
});

it('keeps the banner to one line on the other tabs', () => {
    showSite({ tab: 'settings' });
    const banner = document.querySelector('[role="alert"]')!;
    expect(banner.querySelector('p')?.textContent?.trim()).toBe('This site is down.');
    expect(banner.querySelectorAll('button, a')).toHaveLength(1);
});

it.each([
    ['restart-web', 'Restart the web server?', { daemon: 'web' }],
    ['restart-worker', 'Restart the queue worker?', { daemon: 'worker' }],
    ['restart-all', 'Restart everything of this site?', {}],
])('asks before the restart that ⌘K hands over with %s', (confirm, question, body) => {
    history.replaceState(null, '', `/sites/shop?confirm=${confirm}`);
    showSite();
    expect(openDialog()).toContain(question);
    expect(mock.post).not.toHaveBeenCalled();
    const restart = Array.from(document.querySelectorAll<HTMLElement>('dialog[open] button')).at(-1)!;
    act(() => restart.click());
    expect(mock.post.mock.lastCall?.slice(0, 2)).toEqual(['/sites/shop/restart', body]);
});

it('opens no restart for someone who may not, nor for an unknown name', () => {
    for (const [confirm, can_deploy] of [
        ['restart-all', false],
        ['restart-constructor', true],
    ] as const) {
        history.replaceState(null, '', `/sites/shop?confirm=${confirm}`);
        showSite({ can_deploy });
        expect(openDialog()).toBe('');
    }
});

it('leads every link to the error to the same line and folds the steps on a phone', () => {
    history.replaceState(null, '', '/deployments/run');
    const log = [
        { n: 1, t, step_key: 'health_check', msg: 'Trying /up', kind: 'err' },
        { n: 2, t, step_key: 'health_check', msg: 'MAIL_HOST isn’t set', kind: 'err' },
    ] as const;
    act(() =>
        root.render(
            <DeploymentShow
                site={{ ...site, status: 'up', release_id: 1, release_sha: 'b7e21d0' }}
                deployment={{ ...deployment, full_sha: 'e19c3f4' }}
                steps={steps}
                log={[...log]}
                cause={{ summary: 'Check the site is up failed', detail: 'MAIL_HOST isn’t set' }}
                can_deploy
            />,
        ),
    );
    expect(document.querySelector('[role="status"] b')?.textContent).toBe('The site is up on b7e21d0.');
    expect(named('See line 2 of the log')).toBeDefined();
    expect(named('The error· line 2')).toBeDefined();
    expect(primary()).toEqual(['Add to environment']);

    const fold = document.querySelector<HTMLElement>('[aria-controls="deploy-steps"]')!;
    expect(fold.textContent).toBe('Stopped at Health check');
    expect(fold.getAttribute('aria-expanded')).toBe('false');
    act(() => fold.click());
    expect(fold.getAttribute('aria-expanded')).toBe('true');
    expect(document.querySelector('#deploy-steps')?.className).not.toContain('hidden');
});

it('lists builds that failed on GitHub, a few at first, also before the first deploy', () => {
    history.replaceState(null, '', '/deployments');
    act(() =>
        root.render(
            <DeploymentsIndex
                active={[]}
                failed_builds={[1, 2, 3, 4, 5, 6, 7].map(build)}
                deployments={[]}
                newer_page={null}
                older_page={null}
                filters={{ site: null, result: null }}
                sites={[]}
                many_sites
                site={null}
            />,
        ),
    );
    const rows = () => Array.from(document.querySelectorAll('[aria-labelledby="failed-builds-title"] li'));
    expect(rows()).toHaveLength(3);
    expect(rows()[0].textContent).toContain('Nothing is live yet.');
    expect(rows()[1].textContent).toContain('b7e21d0 is still live.');
    expect(rows()[1].querySelector('a[target="_blank"]')?.getAttribute('href')).toBe(build(2).url);
    act(() => named('Show all 7')!.click());
    expect(rows()).toHaveLength(7);
    expect(document.body.textContent).not.toContain('No deploys yet');
});

const sha = 'a133255'.padEnd(40, 'f');
const repository = 'acme/shop';

function checkCommit(scope: string) {
    const link = document.querySelector<HTMLAnchorElement>(`${scope} a[aria-label="Open a133255 on GitHub"]`);
    expect(link?.href).toBe(`https://github.com/${repository}/commit/${sha}`);
    expect(link?.target).toBe('_blank');
    expect(link?.tabIndex).toBe(0);
    link?.focus();
    expect(document.activeElement).toBe(link);
    expect(link?.parentElement?.closest('a, button')).toBeNull();
}

it.each([390, 1440])('links the last deploy and release without taking over the row at %i px', (width) => {
    vi.stubGlobal('innerWidth', width);
    showSite({ site: { ...site, repository }, deployments: [{ ...deployment, sha }] });
    checkCommit('[aria-labelledby="last-deploy-title"]');
    checkCommit('[aria-labelledby="deploys-title"] [role="row"]');
    expect(named('Cache the cart')?.getAttribute('href')).toBe('/deployments/run');
    showSite({ deployments: [{ ...deployment, sha }] });
    expect(document.body.textContent).toContain('a133255');
    expect(document.querySelector('a[href*="/commit/"]')).toBeNull();
});

it('links the commit in the deploy preview and keeps the title plain', async () => {
    act(() => root.render(<DeployDialog />));
    panelJson.mockResolvedValue({ name: 'shop', site: site.domain, server: 'web', branch: 'main', sha, repository });
    await act(async () => previewDeploy(site.id));
    checkCommit('dialog');
    expect(document.querySelector('dialog h2 a')).toBeNull();
});

it('keeps the project link to the deployment beside the link to the commit', () => {
    const row = { ...deployment, sha, repository, site: 'Shop' };
    act(() => root.render(<LatestDeploys project={{ name: 'Shop', id: 'shop' }} deployments={[row]} />));
    checkCommit('li');
    expect(named('Cache the cart')?.getAttribute('href')).toBe('/deployments/run');
});

it('links both the failed build and the serving commit without losing the run', () => {
    const failed = { ...build(2), site: { ...build(2).site, repository }, sha: 'a133255', full_sha: sha };
    act(() =>
        root.render(
            <DeploymentsIndex
                active={[]}
                deployments={[]}
                failed_builds={[failed]}
                newer_page={null}
                older_page={null}
                filters={{ site: null, result: null }}
                sites={[]}
                many_sites
                site={null}
            />,
        ),
    );
    checkCommit('[aria-labelledby="failed-builds-title"]');
    expect(document.querySelector('a[aria-label="Open b7e21d0 on GitHub"]')).not.toBeNull();
    expect(document.querySelector(`a[href="${failed.url}"]`)).not.toBeNull();
});

it('links releases in the site status and app news', () => {
    showSite({
        site: { ...site, status: 'up', release_sha: sha, repository },
        app_news: {
            sha: 'b7e21d0',
            live: false,
            php: { runs: '8.4', asked: '^8.5', blocked_by: null, suggested: '8.5' },
            extensions: [],
            failing: [],
            queue: null,
        },
    });
    checkCommit('[role="status"]');
    expect(document.querySelector('a[aria-label="Open b7e21d0 on GitHub"]')).not.toBeNull();
});
