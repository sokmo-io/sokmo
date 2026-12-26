// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { DeployDialog, previewDeploy } from '@/components/deploy/DeployDialog';
import DeploymentShow from '@/pages/Deployments/Show';
import type { DeploymentBuild, DeploymentDetail, DeploymentStep, SiteDetail } from '@/types/models';
import type { DeploymentShowPageProps } from '@/types/pages';

const mock = vi.hoisted(() => ({
    post: vi.fn(),
    delete: vi.fn(),
    on: () => () => {},
    start: vi.fn(),
    stop: vi.fn(),
}));
const team = vi.hoisted(() => ({ role: 'owner' }));
const panelJson = vi.hoisted(() => vi.fn());
vi.mock('@/lib/panelHttp', () => ({ panelJson, responseStatus: () => 502 }));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: mock,
    usePage: () => ({
        url: '/deployments/run',
        flash: {},
        props: { team: { id: 'acme' }, teams: [{ id: 'acme', name: 'Acme', role: team.role }] },
    }),
    usePoll: () => mock,
    useForm: (data: object) => ({ data, errors: {} }),
}));

const at = '2026-12-25T10:00:00Z';
const site = {
    id: 'shop',
    name: 'shop',
    slug: 'shop',
    domain: 'shop.example.com',
    runtime: 'php',
    server_name: 'fra-app-1',
    health_path: '/up',
    status: 'up',
    release_id: 1,
    release_sha: '4c1f9aa',
} as SiteDetail;
const deployment = {
    id: 'run',
    release_id: null,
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
const build: DeploymentBuild = {
    state: 'running',
    waits_for: null,
    can_stop: true,
    stopped_by: null,
    memory_mib: 600,
    peak_mib: null,
    problem: null,
    offer: null,
};
const steps = (failed?: string, all: DeploymentStep['status'] = 'pending'): DeploymentStep[] => {
    const keys = ['build_code', 'build_packages', 'migrate', 'before_live', 'try_release', 'switch', 'health_check'];
    const end = failed ? keys.indexOf(failed) : -1;
    return keys.map((key, n) => ({
        position: n + 1,
        key,
        label: key,
        status: n < end ? 'ok' : n === end ? 'failed' : all,
        duration_ms: null,
    }));
};

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.clearAllMocks();
    team.role = 'owner';
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});
const show = (
    of: Partial<DeploymentBuild> | null,
    { status = 'failed', ...more }: Partial<DeploymentShowPageProps> & { status?: DeploymentDetail['status'] } = {},
) =>
    act(() =>
        root.render(
            <DeploymentShow
                deployment={{ ...deployment, status, build_stopped: of?.state === 'stopped' }}
                site={site}
                steps={steps('build_packages')}
                log={[]}
                build={of && { ...build, ...of }}
                can_deploy
                {...more}
            />,
        ),
    );
const text = () => document.body.textContent!.replaceAll('\u00a0', ' ');
const button = (name: string) =>
    [...document.querySelectorAll<HTMLElement>('button, a')].find((one) => one.textContent?.trim().startsWith(name));

it('stops a build on its way, and does not call the page live', () => {
    show({}, { status: 'running', steps: steps() });
    expect(text()).toContain('Visitors stay on 4c1f9aa');
    expect(document.querySelector('.ui-live')).toBeNull();
    act(() => button('Stop')!.click());
    expect(mock.delete).toHaveBeenCalledWith('/deployments/run/build', expect.anything());
    show({ can_stop: false }, { status: 'running', steps: steps() });
    expect(button('Stop')).toBeUndefined();
    // A deploy that GitHub built keeps its mark.
    show(null, { status: 'running', steps: steps() });
    expect(document.querySelector('.ui-live')).not.toBeNull();
});

it('names the site that a build waits for', () => {
    show({ state: 'waiting', waits_for: { site_id: 'blog', name: 'blog' } }, { status: 'queued', steps: steps() });
    expect(text()).toContain('Waiting');
    expect(text()).toContain('Waits for blog, which builds on fra-app-1 now.');
    expect(button('blog')!.getAttribute('href')).toBe('/sites/blog');
});

it('says who stopped a build, without calling it failed', () => {
    show({ state: 'stopped', stopped_by: 'Ada' });
    expect(text()).toContain('Stopped by Ada.');
    expect(text()).toContain('The site is still live on 4c1f9aa.');
    expect(text()).not.toContain('Failed');
    act(() => button('Build again')!.click());
    expect(mock.post).toHaveBeenCalledWith('/deployments/run/build', {}, expect.anything());
});

it('gives more memory and builds again with one press', () => {
    show({
        state: 'failed',
        problem: { code: 'memory', text: 'It needed more.', missing: [], needed_mib: null, free_mib: null },
        offer: { kind: 'memory', memory_mib: 1200, from_disk_mib: 600 },
    });
    expect(text()).toContain('It needed more.');
    expect(text()).toContain('From the disk');
    act(() => button('Allow')!.click());
    expect(mock.post).toHaveBeenCalledWith('/deployments/run/build', { memory_mib: 1200 }, expect.anything());
});

it('leads to the page where the PHP version is changed', () => {
    show({
        state: 'failed',
        problem: {
            code: 'php',
            text: 'It does not work with this PHP.',
            missing: [],
            needed_mib: null,
            free_mib: null,
        },
    });
    expect(button('Open PHP')!.getAttribute('href')).toBe('/sites/shop/php');
    team.role = 'member';
    show(
        {
            state: 'failed',
            problem: { code: 'php', text: 'No.', missing: [], needed_mib: null, free_mib: null },
        },
        { can_deploy: false },
    );
    expect(button('Open PHP')).toBeUndefined();
    expect(button('Build again')).toBeUndefined();
});

it('keeps the old release when the command before going live fails', () => {
    const cause = { summary: 'Run your command before going live failed' };
    show({ state: 'built' }, { steps: steps('before_live'), cause });
    expect(text()).toContain('The site is still live on 4c1f9aa.');
    expect(text()).toContain('Your command before going live failed.');
    expect(text()).not.toContain('migrated');
    expect(text()).toContain('Read the guide');
    show({ state: 'built' }, { steps: steps('before_live'), cause: { ...cause, migrated: true } });
    expect(text()).toContain('Your command before going live failed. The database was migrated already.');
});

it('warns about a failed command after going live, and the release is live', () => {
    show(
        { state: 'built' },
        {
            status: 'succeeded',
            steps: [
                ...steps(undefined, 'ok'),
                { position: 8, key: 'after_live', label: 'Run it', status: 'failed', duration_ms: 700 },
            ],
            site: { ...site, release_sha: 'b7e21d0' },
            warnings: ['The command after going live failed. The release went live.'],
        },
    );
    expect(text()).toContain('The command after going live failed. The release went live.');
    expect(text()).toContain('The command after going live failed');
    expect(text()).not.toContain('Stopped at');
    expect(text()).not.toContain('The site is still live on');
    expect(button('See the log')).toBeDefined();
});

it('offers nothing on a deploy that a newer one replaced', () => {
    show({ state: 'stopped', stopped_by: 'Ada' }, { newest: false });
    expect(text()).toContain('A newer deploy came after this one.');
    expect(text()).not.toContain('Read the guide');
    expect(button('Build again')).toBeUndefined();
});

it('says before a deploy that the server builds first', async () => {
    const plan = { sha: 'b'.repeat(40), name: 'shop', site: 'shop.example.com', branch: 'main', server: 'fra-app-1' };
    act(() => root.render(<DeployDialog />));
    panelJson.mockResolvedValue({ ...plan, message: 'Add cards', live_sha: '4c1f9aa', builds_on: 'server' });
    await act(async () => previewDeploy('shop'));
    expect(text()).toContain('fra-app-1 builds it first. Visitors stay on the live release until then.');
    panelJson.mockResolvedValue({ ...plan, message: 'Add cards', live_sha: null, builds_on: 'server' });
    await act(async () => previewDeploy('shop'));
    expect(text()).toContain('fra-app-1 builds it first.');
    expect(text()).not.toContain('Visitors stay');
});
