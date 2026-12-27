// @vitest-environment happy-dom
import { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import type { SiteDetail } from '@/types/models';

import { DeployDialog, previewDeploy } from './deploy/DeployDialog';
import type { FirstBuild } from './FirstBuild';
import { FirstDeploy } from './FirstDeploy';

const mock = vi.hoisted(() => ({ request: vi.fn(), status: 502 }));
vi.mock('@inertiajs/react', () => ({ Link: 'a', router: { post: vi.fn(), on: () => () => {} } }));
vi.mock('@/lib/panelHttp', () => ({ panelJson: mock.request, responseStatus: () => mock.status }));

const missing: FirstBuild = {
    state: 'no_file',
    repository: 'acme/shop',
    branch: 'main',
    file: null,
    run: null,
    build_file: 'name: Sokmo build\n',
};
const there: FirstBuild = { ...missing, state: 'no_run', file: 'sokmo.yml', build_file: null };
const run = 'https://github.com/acme/shop/actions/runs/702';
const site = { id: 'shop', name: 'shop', domain: 'shop.example.com', branch: 'main', setup_status: 'ok' } as SiteDetail;

/** What the panel says about the build. An error is a GitHub that does not answer. */
let answer: FirstBuild | null | Error;
let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    mock.status = 502;
    mock.request.mockImplementation(({ url }: { url: string }) => {
        if (url.endsWith('/first-build'))
            return answer instanceof Error ? Promise.reject(answer) : Promise.resolve(answer);
        if (url.endsWith('/deploy')) return Promise.resolve({ error: 'Sokmo found no build of main.', no_build: true });
        return new Promise(() => {});
    });
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.clearAllMocks();
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

const settle = () => act(async () => void (await new Promise((done) => setTimeout(done, 5))));
const text = () => document.body.textContent ?? '';
const find = (label: string) =>
    [...document.querySelectorAll<HTMLElement>('button, a')].find((item) => item.textContent?.trim().startsWith(label));
const asked = () => mock.request.mock.calls.filter(([{ url }]) => url.endsWith('/first-build')).length;

async function show(node: ReactNode) {
    act(() => root.render(node));
    await settle();
}
const card = (changes: Partial<SiteDetail> = {}, canDeploy = true, canManage = false) => (
    <FirstDeploy
        site={{ ...site, ...changes }}
        keys={['APP_NAME', 'APP_URL', 'MAIL_HOST']}
        canManage={canManage}
        canDeploy={canDeploy}
        onEnvironment={vi.fn()}
        onDeploy={vi.fn()}
    />
);

it('offers the build file until GitHub has a build, and looks again when asked', async () => {
    answer = missing;
    await show(card());
    expect(text()).toContain('Build file on GitHub: To do');
    expect(text()).toContain('main has no build file yet.');
    const link = find('Add it on GitHub')?.getAttribute('href') ?? '';
    expect(link).toContain('https://github.com/acme/shop/new/main?filename=.github%2Fworkflows%2Fsokmo.yml&value=');

    answer = { ...there, state: 'built', run };
    act(() => find('I added it')!.click());
    await settle();
    expect(text()).toContain('Build file on GitHub: Done');
    expect(find('Check again')).toBeUndefined();
});

it('lets people copy a file that is too long for the address', async () => {
    answer = { ...missing, build_file: 'x'.repeat(7000) };
    await show(card());
    expect(text()).toContain('Copy the file first');
    expect(find('Copy the file')).toBeDefined();
    expect(find('Open GitHub')?.getAttribute('href')).not.toContain('value=');
});

it.each([
    [
        there,
        'To do',
        'sokmo.yml is there, but GitHub has not built main yet.',
        '/acme/shop/actions/workflows/sokmo.yml',
    ],
    [
        { ...there, state: 'other_branch' },
        'To do',
        'A push to main does not start sokmo.yml.',
        '/acme/shop/edit/main/.github/workflows/sokmo.yml',
    ],
    [{ ...there, state: 'running', run }, 'Running', 'GitHub is building main now.', '/runs/702'],
    [{ ...there, state: 'failed', run }, 'Failed', 'The build of main failed on GitHub.', '/runs/702'],
    [{ ...there, state: 'stopped', run }, 'To do', 'The last run of main was stopped', '/runs/702'],
    [{ ...there, state: 'empty', run }, 'To do', 'GitHub has no build of it to deploy.', '/runs/702'],
    [
        { ...there, state: 'gone' },
        'To do',
        'The last build is of a commit that main has no more.',
        '/acme/shop/actions/workflows/sokmo.yml',
    ],
] as const)('says what it found and leads there: %o', async (found, state, words, href) => {
    answer = found;
    await show(card());
    expect(text()).toContain(`Build file on GitHub: ${state}`);
    expect(text()).toContain(words);
    expect(document.querySelector(`a[href$="${href}"]`)).not.toBeNull();
    expect(find('Deploy now')).toBeDefined();
});

it('stays usable and says so when GitHub does not answer', async () => {
    answer = new Error('502');
    await show(card());
    expect(text()).toContain('GitHub does not answer at the moment. You can go on with the other steps.');
    expect(find('Deploy now')).toBeDefined();
    expect(find('GitHub connection')).toBeUndefined();

    mock.status = 409;
    act(() => find('Check again')!.click());
    await settle();
    // Only who may open that page gets its link.
    expect(text()).toContain('Ask an owner or admin to check the GitHub connection of your team.');
    expect(find('GitHub connection')).toBeUndefined();
    await show(card({}, true, true));
    expect(text()).not.toContain('Ask an owner or admin');
    expect(find('GitHub connection')?.getAttribute('href')).toBe('/github');
});

it('opens a file that has the name already for editing, and not as a new one', async () => {
    answer = { ...missing, state: 'other_file', file: 'sokmo.yml' };
    await show(card());
    expect(text()).toContain('Build file on GitHub: To do');
    expect(text()).toContain('it makes no build for Sokmo');
    expect(find('Copy the file')).toBeDefined();
    expect(find('Edit on GitHub')?.getAttribute('href')).toBe(
        'https://github.com/acme/shop/edit/main/.github/workflows/sokmo.yml',
    );
    expect(document.querySelector('a[href*="/new/"]')).toBeNull();
});

it('says that the server builds the site when that was changed in the meantime', async () => {
    answer = missing;
    await show(<DeployDialog />);
    act(() => previewDeploy('shop'));
    await settle();
    await settle();
    answer = null;
    act(() => find('I added it')!.click());
    await settle();
    expect(text()).toContain('The server of this site builds it now');
    expect(text()).not.toContain('Asking GitHub');
    act(() => find('Look again')!.click());
    await settle();
    expect(mock.request.mock.calls.filter(([{ url }]) => url.endsWith('/deploy'))).toHaveLength(2);

    await show(card());
    expect(text()).toContain('Build file on GitHub: Done');
    expect(text()).not.toContain('Asking GitHub');
});

it('has no such step for a site that is built on its server, and asks nothing for a viewer', async () => {
    answer = missing;
    await show(card({ builds_on: 'server' }));
    expect(text()).not.toContain('Build file on GitHub');
    await show(card({}, false));
    expect(text()).toContain('GitHub builds your app with a file in the repository.');
    expect(asked()).toBe(0);
});

it('asks GitHub when a person comes back, and never on a timer', async () => {
    vi.useFakeTimers();
    answer = missing;
    act(() => root.render(card()));
    await act(() => vi.advanceTimersByTimeAsync(5000));
    act(() => void window.dispatchEvent(new Event('focus')));
    expect(asked()).toBe(1);
    await act(() => vi.advanceTimersByTimeAsync(600_000));
    expect(asked()).toBe(1);

    act(() => void window.dispatchEvent(new Event('focus')));
    await act(() => vi.advanceTimersByTimeAsync(10));
    expect(asked()).toBe(2);
    act(() => void window.dispatchEvent(new Event('focus')));
    await act(() => vi.advanceTimersByTimeAsync(10));
    expect(asked()).toBe(2);
});

it('has the same button below the message that there is no build', async () => {
    answer = missing;
    await show(<DeployDialog />);
    act(() => previewDeploy('shop'));
    await settle();
    await settle();
    expect(text()).toContain('Sokmo found no build of main.');
    expect(find('Add it on GitHub')).toBeDefined();
    expect(document.querySelectorAll('dialog')).toHaveLength(1);

    answer = { ...there, state: 'built', run };
    act(() => find('I added it')!.click());
    await settle();
    act(() => find('Look again')!.click());
    await settle();
    expect(mock.request.mock.calls.filter(([{ url }]) => url.endsWith('/deploy'))).toHaveLength(2);
});
