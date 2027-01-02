// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { DeployDialog, previewDeploy } from '@/components/deploy/DeployDialog';
import DeploymentShow from '@/pages/Deployments/Show';
import { guideHref } from '@/lib/guides';
import { siteDetail } from '@/lib/siteTesting';
import type { DeploymentDetail } from '@/types/models';

const panelJson = vi.hoisted(() => vi.fn());
const post = vi.hoisted(() => vi.fn());
vi.mock('@/lib/panelHttp', () => ({ panelJson, responseStatus: () => 502 }));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: { on: () => () => {}, post },
    usePage: () => ({
        url: '/deployments/run',
        flash: {},
        props: { team: { id: 'acme' }, teams: [{ id: 'acme', name: 'Acme', role: 'owner' }] },
    }),
    usePoll: () => ({ start: vi.fn(), stop: vi.fn() }),
    useForm: (data: object) => ({ data, errors: {} }),
}));

const at = '2026-12-25T10:00:00Z';
const site = siteDetail({ runtime: 'php', server_name: 'fra-app-1', release_id: 1, release_sha: '4c1f9aa' });
const deployment = {
    id: 'run',
    release_id: 2,
    sha: 'b7e21d0',
    full_sha: 'b7e21d0'.padEnd(40, '0'),
    message: 'Show the price with tax',
    trigger: 'push',
    actor: 'Ada',
    status: 'failed',
    cause: null,
    findings: [],
    restored_healthy: null,
    previous_release_id: 1,
    previous_sha: '4c1f9aa',
    created_at: at,
    started_at: at,
} as unknown as DeploymentDetail;

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});
const show = (build_stopped: boolean) =>
    act(() =>
        root.render(
            <DeploymentShow
                deployment={{ ...deployment, build_stopped }}
                site={site}
                steps={[
                    { position: 1, key: 'build_code', label: 'Get the code', status: 'skipped', duration_ms: null },
                ]}
                log={[]}
                can_deploy
            />,
        ),
    );
const text = () => document.body.textContent!.replaceAll('\u00a0', ' ');

function queued(wait?: DeploymentDetail['wait'], status: DeploymentDetail['status'] = 'queued') {
    act(() =>
        root.render(
            <DeploymentShow
                deployment={{ ...deployment, status, started_at: undefined, wait }}
                site={{ ...site, server_id: 'fra' }}
                steps={[]}
                log={[]}
                can_deploy
            />,
        ),
    );
}

it('keeps a short wait quiet and drops the explanation when the deploy starts', () => {
    queued();
    expect(text()).toContain('Queued');
    expect(text()).not.toContain('waits for its turn');
    queued('queue');
    expect(text()).toContain('This deploy waits for its turn');
    queued('queue', 'running');
    expect(text()).not.toContain('waits for its turn');
});

it('shows other work on this server with one way to see it', () => {
    queued('server');
    expect(text()).toContain('Another deploy on this server has not ended yet');
    expect(document.querySelector('a[href="/servers/fra"]')?.textContent).toBe('View server');
    expect(text()).not.toContain('waits for its turn');
});

it('gives the command for a missing sign, and none when it could not be read', () => {
    queued('no_sign');
    expect(text()).toContain('Sokmo may have stopped starting deploys');
    expect(text()).toContain('systemctl restart --no-block sokmo-worker');
    queued('unknown');
    expect(text()).toContain('Sokmo cannot tell why this deploy waits');
    expect(text()).not.toContain('sokmo-worker');
});

it('calls a stopped build stopped, and explains no failure', () => {
    show(false);
    expect(text()).toMatch(/failed/i);
    expect(document.querySelector('.text-danger-fg')).not.toBeNull();

    show(true);
    expect(text()).toContain('Stopped');
    expect(text()).not.toMatch(/failed/i);
    expect(document.querySelector('.text-danger-fg')).toBeNull();
    expect([...document.querySelectorAll('button')].some((one) => one.textContent === 'Deploy again')).toBe(true);
});

it('shows a full disk with the way to the server and its guide, and what is still live', () => {
    const findings = [{ message: 'The disk of the server is full', action: 'Free some space, then deploy again.' }];
    act(() =>
        root.render(
            <DeploymentShow
                deployment={{ ...deployment, cause: 'server', findings }}
                site={{ ...site, server_id: 'fra' }}
                steps={[{ position: 1, key: 'download', label: 'Download the release', status: 'failed' }]}
                log={[]}
                can_deploy
            />,
        ),
    );
    expect(text()).toContain('The disk of the server is full. Free some space, then deploy again.');
    const links = [...document.querySelectorAll('a')].map((one) => one.getAttribute('href'));
    expect(links).toContain('/servers/fra');
    expect(links).toContain(guideHref('disk-full'));
    expect(links).not.toContain(guideHref('failed-deploy'));
    expect(text()).toContain('server problem');
    expect(text()).toContain('current');
});

it('has only the first line of the commit as its title, in every state', () => {
    const message = 'Show the price with tax\n\n* Read the rate of the country\n* Round once';
    for (const status of ['running', 'failed'] as const) {
        act(() =>
            root.render(
                <DeploymentShow
                    deployment={{ ...deployment, message, status }}
                    site={site}
                    steps={[]}
                    log={[]}
                    can_deploy
                />,
            ),
        );
        const title = document.querySelector('h1')!;
        expect(title.textContent).toBe('Show the price with tax');
        expect(title.querySelector('[title]')!.getAttribute('title')).toBe(message);
    }
});

it.each([
    { skipped: [], summary: 'Every step is done' },
    { skipped: ['rollback'], summary: 'Every step is done' },
    { skipped: ['try_release', 'rollback'], summary: '1 step skipped' },
    { skipped: ['try_release', 'restart', 'rollback'], summary: '2 steps skipped' },
])('counts skipped steps on a phone, leaving out an unneeded rollback: $skipped', ({ skipped, summary }) => {
    act(() =>
        root.render(
            <DeploymentShow
                deployment={{ ...deployment, status: 'succeeded' }}
                site={site}
                steps={['download', ...skipped].map((key, position) => ({
                    position,
                    key,
                    label: key,
                    status: skipped.includes(key) ? 'skipped' : 'ok',
                }))}
                log={[]}
                can_deploy
            />,
        ),
    );
    expect(document.querySelector('[aria-controls="deploy-steps"]')?.textContent).toBe(summary);
});

it('opens a successful deploy at the command that failed after going live', () => {
    window.location.hash = '#step-9';
    try {
        act(() =>
            root.render(
                <DeploymentShow
                    deployment={{ ...deployment, status: 'succeeded' }}
                    site={site}
                    steps={[
                        { position: 8, key: 'health_check', label: 'Check', status: 'ok', duration_ms: 1 },
                        { position: 9, key: 'after_live', label: 'Run it', status: 'failed', duration_ms: 1 },
                    ]}
                    log={[
                        { msg: 'Healthy', step_key: 'health_check' } as never,
                        { msg: 'Command failed', step_key: 'after_live' } as never,
                    ]}
                    can_deploy
                />,
            ),
        );
        expect(window.location.hash).toBe('#L2');
        expect(document.body.textContent).toContain('Command failed');
    } finally {
        window.location.hash = '';
    }
});

it('opens the log at a step of the build, which comes before the first one', () => {
    window.location.hash = '#step--2';
    act(() =>
        root.render(
            <DeploymentShow
                deployment={deployment}
                site={site}
                steps={[-2, 1].map((position) => ({
                    position,
                    key: `step${position}`,
                    label: 'Step',
                    status: 'ok',
                    duration_ms: 1,
                }))}
                log={['step1', 'step1', 'step-2'].map((step_key) => ({ msg: 'Line', step_key }) as never)}
                can_deploy
            />,
        ),
    );
    expect(window.location.hash).toBe('#L3');
    window.location.hash = '';
});

it.each([
    { health_path: '/', live_sha: null, release_unknown: false, shown: true },
    { health_path: '/ready', live_sha: null, release_unknown: false, shown: true },
    { health_path: '/up', live_sha: null, release_unknown: false, shown: false },
    { health_path: '/', live_sha: '4c1f9aa', release_unknown: false, shown: false },
    { health_path: '/', live_sha: null, release_unknown: true, shown: false },
])(
    'names an unusual page only before the first deploy %o',
    async ({ health_path, live_sha, release_unknown, shown }) => {
        panelJson.mockResolvedValue({
            name: site.name,
            site: site.domain,
            sha: deployment.full_sha,
            health_path,
            live_sha,
            release_unknown,
        });
        act(() => root.render(<DeployDialog />));
        await act(async () => previewDeploy('shop'));
        expect(text()).toContain('Deploy shop?');
        if (shown) {
            expect(text()).toContain(`Sokmo checks the page ${health_path} after each deploy.`);
            expect(text()).not.toContain('checking health');
        } else expect(text()).not.toContain('Sokmo checks');
        expect(text()).not.toContain('Laravel 10');
    },
);

it.each([
    ['github', true, 'Sokmo tries the release first, if the server has room for that.'],
    ['server', true, 'fra-app-1 builds it first. Then Sokmo tries the release, if the server has room for that.'],
    ['server', false, 'fra-app-1 builds it first.'],
])('names the page beside how the release starts: %s %s', async (builds_on, tries_first, before) => {
    const sha = deployment.full_sha;
    panelJson.mockResolvedValue({ name: 'shop', server: 'fra-app-1', sha, health_path: '/', builds_on, tries_first });
    act(() => root.render(<DeployDialog />));
    await act(async () => previewDeploy('shop'));
    expect(text()).toContain(`${before} Sokmo checks the page / after each deploy.`);
});

it.each([
    [true, 'Sokmo tries the release first, if the server has room for that.'],
    [false, 'Sokmo switches releases before checking health.'],
])('says whether a release is tried before visitors get it: %s', async (tries_first, sentence) => {
    panelJson.mockResolvedValue({
        name: 'shop',
        branch: 'main',
        server: 'fra-app-1',
        sha: '4c1f9aa'.padEnd(40, '0'),
        live_sha: '4c1f9aa'.padEnd(40, '0'),
        message: 'Live',
        redeploy: true,
        builds_on: 'github',
        tries_first,
    });
    act(() => root.render(<DeployDialog />));
    await act(async () => previewDeploy('shop'));
    expect(text()).toContain(`This redeploys the live release. ${sentence}`);
});

it('says when the live commit is built again', async () => {
    panelJson.mockResolvedValue({
        name: 'shop',
        branch: 'main',
        server: 'fra-app-1',
        sha: '4c1f9aa'.padEnd(40, '0'),
        live_sha: '4c1f9aa'.padEnd(40, '0'),
        message: 'Live',
        redeploy: false,
        rebuild: true,
        builds_on: 'server',
        tries_first: true,
    });
    act(() => root.render(<DeployDialog />));
    await act(async () => previewDeploy('shop'));
    expect(text()).toContain('This builds the live commit again, into a new release.');
    expect(text()).not.toContain('redeploys the live release');
    expect(text()).toContain(
        'fra-app-1 builds it first. Visitors stay on the live release until then. Then Sokmo tries the release, if the server has room for that.',
    );
    const buttons = [...document.querySelectorAll('button')];
    act(() => buttons.find((button) => button.textContent?.startsWith('Deploy'))!.click());
    // The panel refuses it when the site is built somewhere else by now.
    expect(post.mock.calls[0][1]).toMatchObject({ builds_on: 'server' });
});

it('says only that the status is unknown, and not that anything failed or is on its way', () => {
    const steps = [{ position: 1, key: 'download', label: 'Download', status: 'unknown' as const }];
    act(() =>
        root.render(
            <DeploymentShow
                deployment={{ ...deployment, status: 'unknown', trigger: 'unknown' }}
                site={site}
                steps={steps}
                log={[]}
                can_deploy
            />,
        ),
    );
    const text = document.body.textContent ?? '';
    expect(text).toContain('Unknown');
    expect(text).toContain('Download: unknown');
    expect(text).not.toMatch(/failed|on its way|serving/i);
});

it('ends a long title after three lines only where a mouse can show the rest', () => {
    const message = 'Rework the checkout '.repeat(20).trim();
    for (const status of ['running', 'succeeded'] as const) {
        act(() =>
            root.render(
                <DeploymentShow
                    deployment={{ ...deployment, message, status }}
                    site={site}
                    steps={[]}
                    log={[]}
                    can_deploy
                />,
            ),
        );
        const title = document.querySelector<HTMLElement>('h1 [title]')!;
        expect(title.textContent).toBe(message);
        expect([...title.classList]).toEqual(['sm:pointer-fine:line-clamp-3']);
    }
});
