// @vitest-environment happy-dom
import { act } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { DeployDialog, previewDeploy } from '@/components/deploy/DeployDialog';
import DeploymentShow from '@/pages/Deployments/Show';
import { siteDetail } from '@/lib/siteTesting';
import type { DeploymentBuild, DeploymentDetail, DeploymentStep } from '@/types/models';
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
vi.mock('@inertiajs/react', async (original) => ({
    Link: (await original<typeof import('@inertiajs/react')>()).Link,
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
const site = siteDetail({
    runtime: 'php',
    builds_on: 'server',
    server_name: 'fra-app-1',
    release_id: 1,
    release_sha: '4c1f9aa',
});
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

it('shows the plain steps, and promises no start, when the status or a step is unknown', () => {
    const promise = /on its way|visitors|starts|waiting|waits for/i;
    const states = [{ state: 'running' }, { state: 'waiting', waits_for: { site_id: 'blog', name: 'blog' } }] as const;
    for (const of of states)
        for (const list of [steps(), []]) {
            show(of, { status: 'unknown', steps: list });
            expect(text()).toContain('Unknown');
            expect(text().replace('Waiting for the first line…', '')).not.toMatch(promise);
            expect(document.querySelector('.track')).toBeNull();
            expect(button('Stop')).toBeDefined();
            expect(mock.start).toHaveBeenCalled();
        }
    show({}, { status: 'running', steps: steps(undefined, 'unknown') });
    expect(document.querySelector('.track')).toBeNull();
    expect(text()).toContain('unknown');
    expect(button('Stop')).toBeDefined();
});

it('shows the plain steps when the build state is unknown', () => {
    const html = renderToStaticMarkup(
        <DeploymentShow
            deployment={{ ...deployment, status: 'queued' }}
            site={site}
            steps={[]}
            log={[]}
            build={{ ...build, state: 'unknown', can_stop: false }}
            can_deploy
        />,
    );
    expect(html).toContain('Unknown');
    expect(html).not.toContain('Waiting in the queue');
});

it('promises nothing about a deploy that has steps while its build state is unknown', () => {
    const html = renderToStaticMarkup(
        <DeploymentShow
            deployment={{ ...deployment, status: 'running' }}
            site={site}
            steps={steps()}
            log={[]}
            build={{ ...build, state: 'unknown', can_stop: false }}
            can_deploy
        />,
    );
    expect(html).toContain('Unknown');
    expect(html).not.toContain('Deploying');
    expect(html).not.toContain('on its way');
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

it('names what a build needs free, which can be more than the last one used', () => {
    show({
        state: 'failed',
        problem: { code: 'server_memory', text: 'Too little.', missing: [], needed_mib: 900, free_mib: 600 },
        offer: { kind: 'again' },
    });
    expect(text()).toContain('Free on ');
    expect(text()).toContain('Needed for a build');
    expect(text()).not.toContain('last build');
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

it.each([
    'A migration of the new release failed.',
    'php artisan optimize failed. php artisan migrate ended well before it.',
    'php artisan storage:link failed. php artisan migrate ended well before it.',
])('names the failed command in the migration step for a PHP release — %s', (sentence) => {
    for (const build of [{ state: 'built' } as const, null]) {
        show(build, {
            steps: steps('migrate'),
            cause: { summary: 'Run migrations and optimize failed', migration_failure: sentence },
        });
        expect(text()).toContain(sentence);
        if (sentence.startsWith('php')) expect(text()).not.toContain('A migration of the new release failed.');
    }
});

it('blames no migration when nobody knows which command failed, such as after a lost connection', () => {
    const unknown = { steps: steps('migrate'), cause: { summary: 'Run migrations and optimize failed' } };
    show({ state: 'built' }, unknown);
    expect(text()).toContain('The step with the migrations did not end well.');
    expect(text()).not.toContain('A migration of the new release failed.');
    // Rust and Go apps have only the migrations in that step.
    show({ state: 'built' }, { ...unknown, site: { ...site, runtime: 'rust' } });
    expect(text()).toContain('A migration of the new release failed.');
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

const packages: DeploymentBuild['packages'] = [
    {
        kind: 'php',
        kept: false,
        text: 'This build had to install all packages, because the files that list them changed.',
    },
    { kind: 'frontend', kept: true, text: 'Used the packages kept from an earlier build.' },
];
const wentLive = { status: 'succeeded' as const, steps: steps(undefined, 'ok'), newest: true };
const said = () =>
    [...document.querySelectorAll('dl > div')].map((row) =>
        [row.querySelector('dt')!.lastChild!, row.querySelector('dd')!].map((part) => part.textContent),
    );

it.each([
    ['failed', { state: 'failed' as const }, {}],
    ['live', { state: 'built' as const }, wentLive],
    ['rolled back', { state: 'built' as const }, { ...wentLive, status: 'rolled_back' as const }],
])('says for each kind where the packages of a build came from: %s', (_, of, more) => {
    show({ ...of, packages }, more);
    expect(said()).toEqual([
        ['PHP packages', packages[0].text],
        ['JavaScript packages', packages[1].text],
    ]);
    // It is no fault to install them, so nothing has the colour of one.
    expect(document.querySelector('dl')!.outerHTML).not.toMatch(/attention|danger|warn/);
    // An older agent says nothing, and neither does the page.
    show({ ...of, packages: [] }, more);
    expect(document.querySelector('dl')).toBeNull();
    show(of, more);
    expect(document.querySelector('dl')).toBeNull();
});

const actions = () => document.querySelector<HTMLElement>('[aria-label="More deployment actions"]');
const second = () =>
    [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')].find((one) =>
        one.textContent!.startsWith('Build without kept packages'),
    );

it.each([
    ['failed', { state: 'failed' as const }, {}],
    ['live', { state: 'built' as const }, wentLive],
])('keeps the build without kept packages behind the menu: %s', (_, of, more) => {
    show({ ...of, can_build_fresh: true }, more);
    expect(text()).not.toContain('kept packages');
    act(() => actions()!.click());
    expect(second()!.textContent).toContain('If a package is missing or acts oddly.');
    act(() => second()!.click());
    expect(mock.post).toHaveBeenCalledExactlyOnceWith('/deployments/run/build', { fresh: true }, expect.anything());
});

it('has no such way when the last build used none, and no empty menu', () => {
    show({ state: 'failed' });
    expect(actions()).toBeNull();
    show({ state: 'built', can_build_fresh: false }, wentLive);
    expect(actions()).toBeNull();
    expect(button('Deploy again')).toBeDefined();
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

it('shows the explanation when there is no diagnostic line', () => {
    const message = 'The GitHub App has no access to this repository.';
    for (const build of [{ state: 'failed' } as const, { state: 'built' } as const, null]) {
        const step_key = build?.state === 'failed' ? 'build_code' : 'migrate';
        show(build, {
            steps: steps(step_key),
            cause: { summary: 'Step failed', message, error_line: null },
            log: [{ n: 1, t: at, msg: 'Step failed', kind: 'warn', step_key }],
        });
        expect(text()).toContain(message);
        expect(text()).not.toContain('Sokmo could not tell which line explains the failure.');
        expect(button('See the failed step')).toBeDefined();
    }
});

it('takes an unknown error to the beginning of the failed step, even without output', () => {
    for (const build of [{ state: 'failed' } as const, { state: 'built' } as const, null]) {
        const step_key = build?.state === 'failed' ? 'build_packages' : 'migrate';
        show(build, {
            steps: steps(step_key),
            cause: {
                summary: 'Step failed',
                message: build?.state === 'failed' ? 'A command of the build failed. The log says why.' : undefined,
                error_line: null,
            },
            log: [
                { n: 1, t: at, msg: 'Done', kind: 'ok', step_key: 'build_code' },
                { n: 2, t: at, msg: '$ run', kind: 'info', step_key },
                { n: 3, t: at, msg: 'Step failed', kind: 'warn', step_key },
            ],
        });
        expect(button('See the error')).toBeUndefined();
        expect(text()).toContain('Sokmo could not tell which line explains the failure.');
        window.history.replaceState(null, '', '/deployments/run');
        act(() => button('See the failed step')!.click());
        expect(window.location.hash).toBe('#L2');
    }
});

it.each(['built', 'failed'] as const)(
    'jumps to the missing key and offers the editor only during deploy (%s)',
    (state) => {
        const detail = 'PHP Fatal error: Uncaught RuntimeException: MAIL_HOST is not set';
        const step_key = state === 'built' ? 'migrate' : 'build_packages';
        show(
            { state },
            {
                steps: steps(step_key),
                cause: { summary: 'Run migrations failed', detail, error_line: 2 },
                log: [
                    { n: 1, t: at, msg: 'Checking MAIL_HOST', kind: 'info', step_key },
                    { n: 2, t: at, msg: detail, kind: 'err', step_key },
                    { n: 3, t: at, msg: 'Stack trace:', kind: 'info', step_key },
                ],
            },
        );
        const editor = button('Add to environment');
        if (state === 'built') expect(editor?.getAttribute('href')).toContain('key=MAIL_HOST');
        else expect(editor).toBeUndefined();
        window.history.replaceState(null, '', '/deployments/run');
        act(() => button('See the error')!.click());
        expect(window.location.hash).toBe('#L2');
    },
);

it('links the serving commit in the build story and the attempted commit outside the chart', () => {
    const live = '4c1f9aa'.padEnd(40, 'a');
    show({ state: 'stopped' }, { site: { ...site, repository: 'acme/shop', release_sha: live } });
    expect(document.querySelector('[aria-labelledby="story-title"] a')?.getAttribute('href')).toBe(
        `https://github.com/acme/shop/commit/${live}`,
    );
    expect(document.querySelector('a[aria-label="Open b7e21d0 on GitHub"]')?.getAttribute('href')).toBe(
        `https://github.com/acme/shop/commit/${deployment.full_sha}`,
    );
    expect(document.querySelector('button a, a a, .track a[href*="/commit/"]')).toBeNull();
});

it('keeps the problem without attributing old memory readings to the new server', () => {
    show({
        state: 'failed',
        another_server: true,
        problem: { code: 'server_memory', text: 'Too little.', missing: [], needed_mib: 900, free_mib: 600 },
        offer: null,
    });
    expect(text()).toContain('Too little.');
    expect(text()).not.toContain('Free on fra-app-1');
    expect(text()).not.toContain('Needed for a build');
});
