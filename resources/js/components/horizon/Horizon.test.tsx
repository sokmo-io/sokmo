// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { Processes } from '@/components/site/Processes';
import { StateLine } from '@/components/StateLine';
import { QueuePanel } from '@/pages/Sites/Queue';
import { SettingsPanel } from '@/pages/Sites/Settings';
import type { HorizonChoice, HorizonNow } from '@/types/horizon';
import type { Daemon, SiteDetail } from '@/types/models';
import type { QueueStatus } from '@/types/pages';

const sent = vi.hoisted(() => ({ put: vi.fn(), reload: vi.fn() }));
vi.mock('@inertiajs/react', async (original) => {
    const real = await original<typeof import('@inertiajs/react')>();
    return {
        ...real,
        router: { reload: sent.reload },
        usePage: () => ({ url: '/sites/shop/settings', props: { projects: [], errors: {} } }),
        useForm: (first: object) => {
            const form = real.useForm(first);
            let shape = (data: object) => data;
            return {
                ...form,
                transform: (next: typeof shape) => void (shape = next),
                put: (at: string) => sent.put(at, shape(form.data)),
            };
        },
    };
});

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: () => {}, removeEventListener: () => {} }));
    sent.put.mockReset();
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

const site = {
    id: 'shop',
    name: 'shop',
    slug: 'shop',
    domain: 'shop.example.com',
    server_name: 'fra-app-1',
    runtime: 'php',
    workers: 3,
    queues: ['default', 'mail'],
    setup_status: 'ok',
} as unknown as SiteDetail;
const worker = { kind: 'worker', unit_name: 'shop-worker@.service', status: 'active' } as Daemon;
const text = () => (document.body.textContent ?? '').replaceAll('\u00A0', ' ');
const can: HorizonChoice = { in_app: true, missing: null };
const runs: HorizonNow = {
    redis: 'answers',
    there: true,
    runs: 'horizon',
    processes: 3,
    queues: ['default'],
    quiet: false,
    app_env: null,
    app_env_waits: false,
};

function settings(horizon: HorizonChoice | null | undefined, on = false, canManage = true) {
    const page = { site: { ...site, horizon: on }, daemons: [worker], horizon } as unknown as Parameters<
        typeof SettingsPanel
    >[0]['page'];
    const state = { deploying: false, environmentPending: false } as Parameters<typeof SettingsPanel>[0]['state'];
    act(() => root.render(<SettingsPanel page={page} state={state} canManage={canManage} onDirty={() => {}} />));
}
const choice = (value: string) => document.querySelector<HTMLInputElement>(`input[name=horizon][value=${value}]`);
const link = (words: string) => [...document.querySelectorAll('a')].find((one) => one.textContent === words);

it('says no word of Horizon to an app without it', () => {
    settings(null);
    expect(text()).toContain('Queue workers');
    expect(text()).not.toMatch(/horizon/i);
    act(() => root.render(<QueuePanel site={site} worker={worker} canDeploy horizon={null} />));
    expect(text()).toContain('Workers');
    expect(text()).not.toMatch(/horizon/i);
});

it('offers it beside the usual workers, and sends only the choice', () => {
    settings(can);
    expect(choice('workers')!.checked).toBe(true);
    expect(text()).toContain('A part of Laravel that runs the workers for you.');
    expect(text()).not.toContain('90 MB');
    act(() => choice('horizon')!.click());
    expect(text()).toContain('It takes about 90 MB of memory, and 40 MB more for each process.');
    // These say nothing about Horizon.
    expect(text()).not.toContain('Fewer workers');
    expect(text()).not.toContain('highest priority first');
    act(() => document.querySelector('form')!.requestSubmit());
    expect(sent.put).toHaveBeenCalledWith('/sites/shop', { horizon: true });
});

it.each([
    ['agent', 'fra-app-1 needs a newer sokmo-agent', 'Update the agent'],
    ['redis', 'shop has none yet', 'Add Redis'],
    ['queue', 'the queue of shop is not there yet', 'Move the queue'],
] as const)('says that the %s is missing, and leads there', (missing, words, button) => {
    settings({ in_app: true, missing });
    expect(choice('horizon')!.disabled).toBe(true);
    expect(text()).toContain(words);
    expect(link(button)!.getAttribute('href')).toBe('/sites/shop/redis');
    // The way back is always open.
    settings({ in_app: true, missing }, true);
    expect(choice('workers')!.disabled).toBe(false);
});

it('lets somebody go back when the live release has none', () => {
    settings({ in_app: false, missing: null }, true);
    expect(text()).toContain('The live release has no Horizon, so one usual worker does its jobs.');
    expect(choice('workers')!.disabled).toBe(false);
    settings(can, false, false);
    expect(choice('horizon')!.disabled).toBe(true);
});

it('keeps the choice, and says nothing false, while the live release is not read', () => {
    settings({ in_app: null, missing: null }, true);
    expect(text()).not.toContain('has no Horizon');
    expect(text()).toContain('It takes about 90 MB of memory');
    // Somebody can look at the other one and come back.
    act(() => choice('workers')!.click());
    expect(choice('horizon')!.disabled).toBe(false);
});

it('warns of a queue that nobody reads when the usual worker does the jobs', () => {
    const failed = [{ job_id: '1', name: 'SendReport', queue: 'reports', connection: 'redis', error: 'No' }];
    const show = (horizonNow: HorizonNow) =>
        act(() =>
            root.render(
                <QueuePanel
                    site={{ ...site, horizon: true }}
                    worker={worker}
                    canDeploy
                    horizon={{ in_app: false, missing: null }}
                    horizonNow={horizonNow}
                    queue={{ connection: 'redis', driver: 'redis', waits_for_restart: false }}
                    status={{ state: 'ready', failed_store: 'here', queues: [], failed } as unknown as QueueStatus}
                />,
            ),
        );
    show({ ...runs, runs: 'usual_worker', processes: 0, queues: [] });
    expect(text()).toContain('No worker takes jobs from queue reports now.');
    // Only config/horizon.php knows the queues of Horizon.
    show(runs);
    expect(text()).not.toContain('No worker takes jobs');
});

it('shows a Horizon that a failed setup left on the server', () => {
    act(() =>
        root.render(
            <QueuePanel
                site={{ ...site, horizon: false, setup_status: 'failed' }}
                worker={worker}
                canDeploy
                horizon={can}
                horizonNow={runs}
            />,
        ),
    );
    expect(text()).toContain('still has Horizon');
    expect(text()).not.toContain('shop-worker@');
});

it('gives the title of a bad state its colour, and only that one', () => {
    for (const [tone, colour] of [
        ['bad', 'text-danger-fg'],
        ['warn', 'text-attention-fg'],
        ['ok', 'text-fg'],
    ] as const) {
        act(() => root.render(<StateLine tone={tone} title="Redis does not run." text="" />));
        const classes = [...document.querySelector('b')!.classList].filter((one) => one.endsWith('fg'));
        expect(classes).toEqual([colour]);
    }
});

it('shows how it is on the queue page, in the place of the workers', () => {
    const show = (on: boolean) =>
        act(() =>
            root.render(
                <QueuePanel
                    site={{ ...site, horizon: on }}
                    worker={worker}
                    states={['active', 'active', 'active']}
                    canDeploy
                    horizon={can}
                    horizonNow={on ? runs : undefined}
                />,
            ),
        );
    show(false);
    expect(text()).toContain('shop-worker@3.service');
    expect(link('Choose it in Settings')!.getAttribute('href')).toBe('/sites/shop/settings');
    show(true);
    expect(text()).toContain('Horizon is running with 3 processes.');
    expect(text()).not.toContain('shop-worker@');
});

it('counts one process on the overview', () => {
    const show = (on: boolean) =>
        act(() =>
            root.render(
                <Processes
                    site={{ ...site, horizon: on }}
                    daemons={[worker]}
                    queue={{ connection: 'redis', driver: 'redis', waits_for_restart: false }}
                    state={{ setup: 'ok' } as Parameters<typeof Processes>[0]['state']}
                    setup={{} as Parameters<typeof Processes>[0]['setup']}
                    restart={{} as Parameters<typeof Processes>[0]['restart']}
                    canManage={false}
                    canDeploy={false}
                    onOpenLog={() => {}}
                />,
            ),
        );
    show(false);
    expect(text()).toContain('×3');
    show(true);
    expect(text()).toContain('Horizon');
    expect(text()).not.toContain('×3');
});
