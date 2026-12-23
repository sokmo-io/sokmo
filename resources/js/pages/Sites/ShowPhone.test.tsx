// @vitest-environment happy-dom
import { act, useState } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { QueuePanel } from '@/pages/Sites/Queue';
import Show from '@/pages/Sites/Show';
import type { SiteDetail } from '@/types/models';
import type { SiteShowPageProps } from '@/types/pages';

const mock = vi.hoisted(() => ({
    put: vi.fn(),
    post: vi.fn(),
    reload: vi.fn(),
    visit: vi.fn(),
    request: vi.fn(() => new Promise(() => {})),
    start: vi.fn(),
    stop: vi.fn(),
}));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: mock,
    http: { getClient: () => mock },
    usePage: () => ({ url: location.pathname, props: {} }),
    usePoll: () => mock,
    useForm: (initial: Record<string, unknown>) => {
        const [data, setData] = useState(initial);
        const [errors, setErrors] = useState<Record<string, string>>({});
        return {
            data,
            errors,
            isDirty: JSON.stringify(data) !== JSON.stringify(initial),
            setData: (key: string | object, value: unknown) =>
                setData((old) => (typeof key === 'string' ? { ...old, [key]: value } : { ...key })),
            clearErrors: () => setErrors({}),
            reset: () => setData(initial),
            setDefaults: () => {},
            put: (url: string, options: { onError: () => void }) =>
                mock.put(url, data, (failed: Record<string, string>) => {
                    setErrors(failed);
                    options.onError();
                }),
        };
    },
}));

const site = {
    id: 'shop',
    name: 'store',
    slug: 'store',
    base_dir: '/home/app/store',
    domain: 'shop.example.com',
    repository: 'acme/store',
    branch: 'main',
    health_path: '/up',
    binary_name: 'store',
    server_name: 'web-1',
    runtime: 'go',
    status: 'up',
    setup_status: 'ok',
    release_id: 'r1',
    release_sha: 'abc',
    port: 8001,
    workers: 2,
    queues: ['high'],
} as unknown as SiteDetail;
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
    expect(mock.put.mock.calls[0]![1]).toMatchObject({ workers: 3, port: 8001, name: 'store' });
    act(() => void mock.put.mock.calls[0]![2]({ workers: 'The server has no room for 3.' }));
    expect(document.querySelector('[role=alert]')?.textContent).toContain('The server has no room for 3.');
    expect(button('Queue workers3')!.textContent).toContain('Needs a change');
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
        root.render(<QueuePanel site={site} canDeploy states={null} status={{ state: 'ready', queues: [], failed }} />),
    );
    expect(button('Retry', document.querySelector('ul')!)).toBeUndefined();
    press('SendMail');
    expect(sheet()!.textContent).toContain('at 1');
    press('Retry', sheet()!);
    expect(mock.post.mock.calls[0]!.slice(0, 2)).toEqual(['/sites/shop/queue', { action: 'retry', job_id: '83' }]);
});
