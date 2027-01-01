// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { SitePlace } from '@/components/SitePlace';
import { SiteRunsCard } from '@/components/SiteRuns';
import { siteDetail } from '@/lib/siteTesting';
import type { SiteBuild, SiteDetail } from '@/types/models';

import { BuildPanel, BuildSummary } from './BuildPanel';

const put = vi.hoisted(() => vi.fn());
const panelJson = vi.hoisted(() => vi.fn());
vi.mock('@/lib/panelHttp', () => ({ panelJson, responseStatus: () => 502 }));
vi.mock('@/hooks/useSiteSwitcher', () => ({ useSiteSwitcher: () => undefined }));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    router: { put },
    usePage: () => ({ url: '/sites/shop/build', props: {}, flash: {} }),
}));

const site = siteDetail({ runtime: 'php', server_name: 'fra-app-1', builds_on: 'server' });
const none = { value: null, suggestion: null, custom: false };
const build: SiteBuild = {
    builds_on: 'server',
    refusal: null,
    frontend: null,
    frontend_refusal: null,
    too_small: null,
    too_small_for_heavy: null,
    commands: {
        install: { value: 'composer install', suggestion: 'composer install', custom: false },
        before_live: none,
        after_live: none,
    },
    has_composer_auth: false,
    memory: { limit_mib: 600, suggested_mib: 600, custom: false, peak_mib: 340, free_mib: 1300 },
    waiting_push: null,
    tries_first: true,
    composer: { version: '2.9.3', installs_first: false },
    last: [],
};

let root: Root;
let wide = true;
const onDirty = vi.fn();
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    wide = true;
    vi.stubGlobal('matchMedia', () => ({
        matches: wide,
        addEventListener: () => {},
        removeEventListener: () => {},
    }));
    vi.clearAllMocks();
    panelJson.mockResolvedValue({ workflow: false, file: null, builds_branch: null, build_file: 'name: Sokmo' });
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});
const show = (more: Partial<SiteBuild> | null = {}, may = true) =>
    act(async () =>
        root.render(
            <BuildPanel
                site={{ ...site, builds_on: more?.builds_on ?? 'server' }}
                build={more && { ...build, ...more }}
                canManage={may}
                canDeploy={may}
                onDirty={onDirty}
            />,
        ),
    );
const text = () => document.body.textContent!;
const label = (item: Element) => {
    const shown = item.cloneNode(true) as Element;
    // The words of a button while it works stand in the same place.
    shown.querySelectorAll('[aria-hidden="true"]').forEach((one) => one.remove());
    return shown.textContent?.trim();
};
const named = (name: string) =>
    [...document.querySelectorAll<HTMLElement>('button, a')].find((one) => label(one) === name);
const press = (name: string) => act(() => named(name)!.click());
const dialog = () => document.querySelector('dialog[open]')?.textContent ?? '';
const type = (field: HTMLTextAreaElement, value: string) =>
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')!.set!.call(field, value);
        field.dispatchEvent(new Event('input', { bubbles: true }));
    });
const fields = () => [...document.querySelectorAll<HTMLTextAreaElement>('section textarea:not(dialog textarea)')];
const radio = (value: string) => document.querySelector<HTMLInputElement>(`input[value="${value}"]`)!;

it('saves only what changed, all in one', async () => {
    await show();
    expect(text()).toContain('Sokmo filled them in');
    expect(text()).not.toContain('not saved');
    type(fields()[1], 'php artisan search:index');
    expect(text()).toContain('1 change not saved');
    expect(onDirty).toHaveBeenLastCalledWith(true);
    press('Save');
    expect(put).toHaveBeenCalledWith(
        '/sites/shop/build',
        { before_live: 'php artisan search:index' },
        expect.anything(),
    );
    act(() => void put.mock.lastCall![2].onError({ before_live: 'It is too long.' }));
    expect(text()).toContain('It is too long.');
    expect(fields()[1].getAttribute('aria-invalid')).toBe('true');
    press('Discard');
    expect(fields()[1].value).toBe('');
    expect(text()).not.toContain('It is too long.');
    expect(onDirty).toHaveBeenLastCalledWith(false);
});

it('says before the switch that a server cannot build a frontend, or has little memory for it', async () => {
    const small = 'This app needs a server with 1 GB of memory to build, and fra-app-1 has less.';
    const old = 'fra-app-1 needs sokmo-agent 0.19.0 to build an app with a frontend.';
    const github = { builds_on: 'github' as const, frontend_refusal: old, too_small: small };
    await show(github);
    expect(text()).not.toContain('needs sokmo-agent');
    expect(radio('server').disabled).toBe(false);
    // The branch says that the app has one, although no build read it yet.
    const frontend = { library: 'react', node: '26', manager: 'npm' };
    panelJson.mockResolvedValue({ workflow: true, server_build: { possible: true, reason: null, frontend } });
    act(() => root.unmount());
    root = createRoot(document.body.appendChild(document.createElement('div')));
    await show(github);
    expect(text()).toContain(old);
    expect(radio('server').disabled).toBe(true);
    // Too little memory is a warning. A person may know better.
    await show({ ...github, frontend_refusal: null });
    expect(text()).toContain(small);
    expect(radio('server').disabled).toBe(false);
});

it('says what a failed command leaves live', async () => {
    await show();
    expect(text()).toContain('After the migrations. If it fails, the old release stays.');
    expect(text()).toContain('If it fails, the new release stays live.');
});

it('asks before the next build runs somewhere else', async () => {
    await show();
    act(() => radio('github').click());
    expect(put).not.toHaveBeenCalled();
    expect(dialog()).toContain('Build on GitHub Actions?');
    expect(dialog()).toContain('Your repository needs one file.');
    expect(dialog()).toContain('The site stays as it is. The next push builds the new way.');
    press('Use GitHub Actions');
    expect(put).toHaveBeenCalledWith('/sites/shop/build', { builds_on: 'github' }, expect.anything());
    act(() => void put.mock.lastCall![2].onError({ build: 'A build runs now.' }));
    expect(dialog()).toContain('A build runs now.');
});

it('goes back to the server, with Composer when it is new there', async () => {
    await show({ builds_on: 'github', composer: { version: null, installs_first: true } });
    // GitHub installs the packages with the build file.
    expect(fields()).toHaveLength(2);
    expect(text()).not.toContain('Memory for a build');
    act(() => radio('server').click());
    expect(dialog()).toContain('Build on fra-app-1?');
    expect(dialog()).toContain('only build code you trust.');
    expect(dialog()).toContain('Composer is new on fra-app-1. Sokmo installs it with the first build.');
});

it.each([
    [{ workflow: true, builds_branch: true }, 'has the build file already'],
    [{ workflow: false, builds_branch: null }, 'you add it in the next step'],
    [{ workflow: true, builds_branch: false }, 'does not build this branch yet'],
    [{ workflow: null, builds_branch: null }, 'GitHub Actions needs a build file'],
])('says about the build file only what GitHub said: %o', async (said, words) => {
    panelJson.mockResolvedValue({ file: said.workflow ? 'sokmo.yml' : null, ...said });
    await show();
    act(() => radio('github').click());
    expect(dialog()).toContain(words);
});

it('leaves the server out of the choice when it cannot build this app', async () => {
    await show({ builds_on: 'github', refusal: 'This app needs Node.js.' });
    expect(radio('server').disabled).toBe(true);
    expect(text()).toContain('Not possible yet.');
    expect(text()).toContain('This app needs Node.js.');
    // A site that builds there already keeps its choice and reads why the next build fails.
    await show({ refusal: 'This app needs Node.js.' });
    expect(text()).not.toContain('Nothing to set up.');
    expect(radio('server').checked).toBe(true);
    expect(radio('github').disabled).toBe(false);
});

it.each([
    ['server', { possible: true, reason: null }],
    ['github', { possible: false, reason: 'The frontend needs Node.js.' }],
    [null, null],
])('suggests %s after it read the repository', async (place, server_build) => {
    panelJson.mockResolvedValue({ workflow: false, file: null, builds_branch: null, build_file: '', server_build });
    await show({ builds_on: 'github' });
    for (const each of ['server', 'github'])
        expect(radio(each).closest('label')!.textContent!.includes('Suggested')).toBe(each === place);
});

it('never shows a saved sign-in, also not the one that was just typed', async () => {
    await show({ has_composer_auth: true });
    expect(text()).toContain('A sign-in is saved.');
    press('Change the sign-in for private packages');
    expect(dialog()).toContain('Only Sokmo’s own download step uses it. No command and no package of the app sees it.');
    expect(dialog()).toContain('The saved one is never shown.');
    const field = () => document.querySelector<HTMLTextAreaElement>('dialog[open] textarea')!;
    expect(field().value).toBe('');
    type(field(), 'secret');
    press('Save');
    expect(put).not.toHaveBeenCalled();
    expect(dialog()).toContain('auth.json');
    const auth = '{"http-basic":{"packages.example.com":{"username":"a","password":"b"}}}';
    type(field(), auth);
    press('Save');
    expect(put).toHaveBeenCalledWith('/sites/shop/build', { composer_auth: auth }, expect.anything());
    act(() => {
        put.mock.lastCall![2].onSuccess();
        put.mock.lastCall![2].onFinish();
    });
    expect(document.querySelector('dialog[open]')).toBeNull();
    press('Change the sign-in for private packages');
    expect(field().value).toBe('');
    press('Remove');
    expect(put).toHaveBeenLastCalledWith('/sites/shop/build', { composer_auth: null }, expect.anything());
});

it('says that a push during a build is next, without anything to press', async () => {
    await show({ waiting_push: { sha: 'b7e21d0ffff', message: 'Add gift cards' } });
    expect(text()).toContain('b7e21d0 is next. It builds when the build that runs now has ended.');
    expect(named('Deploy it')).toBeUndefined();
});

it('promises nothing about a push that GitHub did not confirm yet', async () => {
    await show({
        waiting_push: { sha: 'b7e21d0ffff', message: 'Add gift cards', unsure_since: '2026-12-26T01:00:00Z' },
    });
    expect(text()).toContain('b7e21d0 waits. Sokmo asks GitHub which commit is the newest before it builds.');
    expect(text()).not.toContain('is next');
});

it('changes nothing for a reader', async () => {
    await show({ has_composer_auth: true }, false);
    expect(fields().every((field) => field.disabled)).toBe(true);
    expect(radio('github').disabled).toBe(true);
    expect(text()).toContain('A sign-in is saved.');
    expect(named('Change the sign-in for private packages')).toBeUndefined();
});

it('opens a command in a sheet on a phone', async () => {
    wide = false;
    await show();
    expect(fields()).toHaveLength(0);
    act(() =>
        [...document.querySelectorAll('button')].find((one) => one.textContent?.includes('Before going live'))!.click(),
    );
    expect(dialog()).toContain('After the migrations.');
    type(document.querySelector('dialog[open] textarea')!, 'php artisan search:index');
    press('Done');
    expect(text()).toContain('Not saved');
    expect(text()).toContain('1 change not saved');
});

it('has a place for the page while it loads', async () => {
    await show(null);
    expect(text()).toContain('Loading how it is built');
});

it('links the last build that failed', () => {
    act(() =>
        root.render(
            <BuildSummary
                site={site}
                build={{
                    ...build,
                    last: [
                        {
                            deployment_id: 'd',
                            sha: 'b7e21d0',
                            state: 'failed',
                            at: '',
                            total_ms: 1,
                            peak_mib: null,
                            steps: {},
                        },
                    ],
                }}
            />,
        ),
    );
    expect(text()).toContain('The last build did not finish.');
    expect(named('See why')!.getAttribute('href')).toBe('/deployments/d');
});

it('says about the last good build why it was quick or not', async () => {
    const one = {
        deployment_id: 'd',
        sha: 'b7e21d0',
        state: 'built' as const,
        at: '2026-12-28T10:00:00Z',
        total_ms: 12_000,
        peak_mib: 340,
        steps: {},
    };
    const kept = { ...one, packages: [{ kind: 'php' as const, kept: true, text: 'Used the packages kept.' }] };
    const other = {
        ...one,
        packages: [{ kind: 'php' as const, kept: false, text: 'This build had to install all packages.' }],
    };
    await show({ last: [{ ...one, state: 'failed' as const }, kept, other] });
    expect(text()).toContain('Used the packages kept.');
    expect(text()).not.toContain('had to install all packages');
    await show({ last: [one] });
    expect(document.querySelector('dl')).toBeNull();
    expect(document.querySelector('[aria-labelledby="last-builds-title"] a[href="/deployments/d"]')).not.toBeNull();
    expect(document.querySelector('[aria-labelledby="last-builds-title"] a[href*="/commit/"]')).toBeNull();
});

it('stands below Settings: Settings stays marked, and the menu leads out of the site', () => {
    act(() => root.render(<SitePlace site={site} tab="build" back={{ href: '/sites', label: 'Sites' }} />));
    const links = [...document.querySelectorAll('a')];
    expect(links[0].getAttribute('href')).toBe('/sites');
    const marked = document.querySelectorAll('[aria-current]');
    expect([...marked].map((one) => one.textContent)).toEqual(['Settings']);
    expect(links.some((one) => one.textContent === 'Build')).toBe(false);
});

it('is reached from Settings, only for a PHP site', () => {
    const runs = (more: Partial<SiteDetail>) =>
        act(() => root.render(<SiteRunsCard site={{ ...site, ...more }} canManage />));
    runs({});
    expect(text()).toContain('On its server');
    expect(named('Open Build')!.getAttribute('href')).toBe('/sites/shop/build');
    runs({ builds_on: 'github' });
    expect(text()).toContain('GitHub Actions');
    runs({ runtime: 'rust' });
    expect(named('Open Build')).toBeUndefined();
});

it.each([true, false])('warns in Settings when pushes go elsewhere, wide=%s', async (roomy) => {
    wide = roomy;
    panelJson.mockResolvedValue('elsewhere');
    await act(async () => root.render(<SiteRunsCard site={site} canManage />));
    expect(text()).toContain('GitHub sends pushes to another address');
    expect(text()).not.toContain('A push to it is built and deployed');
    expect(document.querySelector('a[href="/github"]')).toBeTruthy();
});

it('does not warn about a move when GitHub gives no answer', async () => {
    panelJson.mockResolvedValue('unknown');
    await act(async () => root.render(<SiteRunsCard site={site} canManage={false} />));
    expect(text()).not.toContain('another address');
    expect(document.querySelector('a[href="/github"]')).toBeNull();
});

it.each([390, 1440])('links the waiting push by its entire hash at %i px', async (width) => {
    wide = width >= 640;
    const sha = 'b7e21d0'.padEnd(40, 'f');
    await show({ waiting_push: { sha, message: 'Add gift cards' } });
    const link = document.querySelector<HTMLAnchorElement>('a[aria-label="Open b7e21d0 on GitHub"]');
    expect(link?.href).toBe(`https://github.com/acme/shop/commit/${sha}`);
    expect(link?.target).toBe('_blank');
    expect(document.querySelector('button a, a a')).toBeNull();
});

it.each(['server', 'github'])('shows the waiting push before choosing %s for an unknown place', async (place) => {
    await show({ builds_on: 'unknown', waiting_push: { sha: 'b7e21d0ffff', message: 'Add gift cards' } });
    expect(text()).toContain('Add gift cards');
    expect(text()).toContain('b7e21d0 waits');
    expect(text()).not.toContain('the build that runs now');
    act(() => radio(place).click());
    expect(dialog()).toContain('builds the waiting push now');
    expect(dialog()).not.toContain('The next push');
});

it('shows an unknown build place without selecting or offering it', async () => {
    await show({ builds_on: 'unknown' });
    expect(text()).toContain('Unknown');
    expect(text()).toContain('Update Sokmo');
    expect(radio('github').checked).toBe(false);
    expect(radio('server').checked).toBe(false);
    expect(radio('unknown')).toBeNull();
    // Nothing stands at the side, so no room is kept for it.
    expect(text()).not.toContain('After each push');
    expect(document.querySelector('[class*="_340px"]')).toBeNull();
    act(() => radio('github').click());
    expect(dialog()).toContain('Unknown');
});
