// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import DeploymentShow from '@/pages/Deployments/Show';
import { siteDetail } from '@/lib/siteTesting';
import type { DeployChanges, DeploymentStep } from '@/types/models';
import type { DeploymentShowPageProps } from '@/types/pages';

const mock = vi.hoisted(() => ({
    post: vi.fn(),
    visit: vi.fn(),
    on: () => () => {},
    reload: vi.fn(),
    start: vi.fn(),
    stop: vi.fn(),
}));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: mock,
    usePage: () => ({
        url: location.pathname,
        flash: {},
        props: { team: { id: 'acme' }, teams: [{ id: 'acme', name: 'Acme', role: 'owner' }] },
    }),
    usePoll: (interval: number, ask: () => object, options: object) => ({
        start: () => mock.start(interval, ask(), options),
        stop: () => mock.stop(interval),
    }),
}));

const t = '2026-12-21T10:00:00Z';
const changes: DeployChanges = {
    source: 'listed',
    commits: Array.from({ length: 6 }, (_, n) => ({
        sha: `8c1f2a${n}`,
        title: n === 0 ? '<img src=x onerror=alert(1)>' : `Commit ${n}`,
        author: n % 2 ? 'Jo' : 'Sam',
    })),
    total: 6,
    files: { total: 3, app: 2, tests: 1, pages: 0, database: 0, more: false },
    keys: [{ name: 'GIFT_CARD_KEY', what: 'new', by: 'Sam', agent: false, at: t }],
    more_keys: 0,
    php: [],
    migrations: { names: ['2026_12_20_101500_create_gift_cards_table'], count: 1 },
    compare_url: 'https://github.com/acme/shop/compare/a...b',
    before: { sha: '4e7a9d0', message: 'Faster search page', deployment: 'older', live_ms: 60_000 },
    nothing_before: false,
    live: true,
    live_from: t,
    live_until: null,
    next: null,
    health: null,
};
const steps: DeploymentStep[] = [
    { position: 1, key: 'download', label: 'Download the release', status: 'ok', duration_ms: 2100 },
    { position: 2, key: 'restart', label: 'Restart the app', status: 'ok', duration_ms: 1800 },
];

const scrolled = vi.fn();
let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.clearAllMocks();
    Element.prototype.scrollIntoView = scrolled;
    history.replaceState(null, '', '/deployments/run');
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

function show(props: Partial<DeploymentShowPageProps> = {}) {
    const page = {
        deployment: {
            id: 'run',
            release_id: 2,
            sha: '8c1f2ab',
            full_sha: '8c1f2ab'.padEnd(40, 'b'),
            branch: 'main',
            message: 'Ship gift cards\n\nWith more words.',
            trigger: 'push',
            actor: 'Sam',
            status: 'succeeded',
            created_at: t,
        },
        site: siteDetail(),
        steps,
        log: [{ t: 1766311200, msg: 'Downloaded', kind: 'info', step: 1 }],
        newest: true,
        can_deploy: true,
        rollback_sha: '4e7a9d0',
        changes,
        ...props,
    } as unknown as DeploymentShowPageProps;
    act(() => root.render(<DeploymentShow {...page} />));
}
const text = () => document.body.textContent ?? '';
const button = (label: string) =>
    Array.from(document.querySelectorAll<HTMLElement>('button, a')).find((one) => one.textContent?.trim() === label);

it('shows what came with a deploy, with the message of a commit as text', () => {
    show();
    expect(text()).toContain('From the last release to this one');
    expect(text()).toContain('6 commits by 2 people');
    expect(text()).toContain('2026_12_20_101500_create_gift_cards_table');
    expect(text()).toContain('GIFT_CARD_KEY');
    expect(text()).toContain('<img src=x onerror=alert(1)>');
    expect(document.querySelector('img[src="x"]')).toBeNull();
    expect(text()).not.toContain('Commit 5');
    act(() => button('2 more')!.click());
    expect(text()).toContain('Commit 5');
});

it('opens the log on request', () => {
    show();
    expect(document.querySelector('#log-title')).toBeNull();
    act(() => button('Open the log, 1 line')!.click());
    expect(document.querySelector('#log-title')).not.toBeNull();
    expect(scrolled).toHaveBeenCalled();
});

it('names a step that was left out, and leads to the reason in the log', () => {
    const skipped = { label: 'Left out', status: 'skipped' as const, duration_ms: 0 };
    show({
        steps: [
            ...steps,
            { ...skipped, position: 3, key: 'try_release' },
            { ...skipped, position: 4, key: 'rollback' },
        ],
        log: [{ t: 1766311200, msg: 'The server has too little free memory.', kind: 'warn', step_key: 'try_release' }],
    } as unknown as Partial<DeploymentShowPageProps>);
    expect(text().match(/skipped/g)).toHaveLength(1);
    act(() => button('Trialskipped')!.click());
    expect(document.querySelector('#log-title')).not.toBeNull();
    expect(text()).toContain('too little free memory');
});

it('offers the way back only for the release that is live', () => {
    show();
    expect(button('Roll back')?.getAttribute('href')).toBe('/sites/shop?confirm=rollback');
    show({
        changes: { ...changes, live: false, live_until: t, next: { id: 'new', sha: '9d0e1f2', message: 'Fix it' } },
    });
    expect(button('Roll back')).toBeUndefined();
    expect(button('Fix it')?.getAttribute('href')).toBe('/deployments/new');
});

it('keeps the live output first for a deploy that did not go live', () => {
    show({ changes: null });
    expect(text()).not.toContain('What changed');
    expect(document.querySelector('#log-title')).not.toBeNull();
});

it('says where the packages came from, and keeps the second way to build in the menu', () => {
    const kept = 'Used the packages kept from an earlier build.';
    const build = {
        state: 'built',
        packages: [{ kind: 'php', kept: true, text: kept }],
        can_build_fresh: true,
    } as unknown as DeploymentShowPageProps['build'];
    const entries = () => {
        act(() => document.querySelector<HTMLElement>('[aria-label="More deployment actions"]')!.click());
        return [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')].map((one) => one.textContent);
    };
    show({ build });
    expect(text()).toContain(kept);
    expect(text()).not.toContain('Build without kept packages');
    const [again, fresh] = entries();
    expect(again).toContain('Deploy again');
    expect(fresh).toContain('Build without kept packages');
    act(() => root.unmount());
    root = createRoot(document.body.appendChild(document.createElement('div')));
    show();
    expect(document.querySelector('dl')).toBeNull();
    expect(entries().join(' ')).not.toContain('kept packages');
});

it('links each commit and keeps the previous deployment reachable', () => {
    const sha = '8c1f2a0'.padEnd(40, 'a');
    show({
        changes: { ...changes, commits: [{ ...changes.commits[0], sha }] },
    });
    for (const hash of [sha, '4e7a9d0', '8c1f2ab'.padEnd(40, 'b')]) {
        expect(document.querySelector(`a[href="https://github.com/acme/shop/commit/${hash}"]`)).not.toBeNull();
    }
    expect(button('Faster search page')?.getAttribute('href')).toBe('/deployments/older');
    expect(document.querySelector('a a, button a')).toBeNull();
});

it('keeps both destinations when the next deployment has no message', () => {
    show({ changes: { ...changes, live: false, next: { id: 'next', sha: 'a133255', message: '' } } });
    expect(button('a133255')?.getAttribute('href')).toBe('/deployments/next');
    expect(document.querySelector('a[href="https://github.com/acme/shop/commit/a133255"]')).not.toBeNull();
    expect(document.querySelector('a a, button a')).toBeNull();
});

it('loads the comparison each minute while the release is live and stops when replaced', () => {
    show();
    expect(text()).toContain('Live for');
    expect(mock.start).toHaveBeenCalledExactlyOnceWith(
        60000,
        expect.objectContaining({ only: ['changes', 'site', 'newest', 'rollback_sha'] }),
        expect.objectContaining({ background: 'pause' }),
    );
    const side = { minutes: 5, checks: 5, failed: 0, ms: 100 };
    show({ changes: { ...changes, health: { verdict: 'same', before: side, now: side } } });
    expect(text()).toContain('Typical answer time');
    mock.start.mockClear();
    show({ changes: { ...changes, live: false, next: { id: 'new', sha: '9d0e1f2', message: 'Fix it' } } });
    expect(text()).not.toContain('Live for');
    expect(text()).toContain('took its place');
    expect(mock.stop).toHaveBeenCalledWith(60000);
    expect(mock.start).not.toHaveBeenCalled();
});

it('asks only whether the commits arrived while they are pending and leaves an open menu alone', () => {
    show({ changes: { ...changes, source: 'pending' } });
    expect(mock.start).toHaveBeenCalledExactlyOnceWith(
        3000,
        expect.objectContaining({ only: ['release_news'] }),
        expect.objectContaining({ background: 'pause' }),
    );
    const ask = mock.start.mock.calls[0][1];
    ask.onBeforeUpdate({ props: { release_news: { live: true, pending: true } } });
    expect(mock.reload).not.toHaveBeenCalled();
    act(() => document.querySelector<HTMLElement>('[aria-label="More deployment actions"]')!.click());
    expect(document.querySelector('[role="menuitem"]')).not.toBeNull();
    for (const news of [
        { live: true, pending: false },
        { live: false, pending: true },
    ]) {
        mock.reload.mockClear();
        ask.onBeforeUpdate({ props: { release_news: news } });
        expect(mock.reload.mock.lastCall![0].only).toContain('changes');
    }
    show();
    expect(document.querySelector('[role="menuitem"]')).not.toBeNull();
    expect(scrolled).not.toHaveBeenCalled();
});
