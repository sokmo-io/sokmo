// @vitest-environment happy-dom
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';

import type { DeploymentRow, DeploymentStep } from '@/types/models';

import { LastDeploy } from './LastDeploy';

vi.mock('@inertiajs/react', () => ({ Link: 'a', usePage: () => ({ props: {} }) }));

const deployment: DeploymentRow = {
    id: 'dep_1',
    sha: 'a133255',
    message: 'Sort the orders',
    trigger: 'manual',
    actor: 'Ada',
    status: 'succeeded',
    cause: null,
    findings: null,
    restored_healthy: null,
    created_at: '2027-01-02T10:00:00Z',
};
/** A site that is built on its own server has this many steps. */
const steps = (last: Partial<DeploymentStep> = {}): DeploymentStep[] =>
    Array.from({ length: 15 }, (_, index) => ({
        position: index + 1,
        label: `Step ${index + 1}`,
        status: 'ok' as const,
        duration_ms: index === 3 ? 18_000 : 900,
        ...(index === 14 ? last : {}),
    }));
/** Figures keep their unit with a space that does not break. */
const words = (element: Element) => element.textContent!.replaceAll('\u00a0', ' ');
const show = (list: DeploymentStep[]) => {
    const page = document.createElement('div');
    page.innerHTML = renderToStaticMarkup(<LastDeploy deployment={deployment} steps={list} />);
    return page;
};

it('puts the steps of a finished deploy in one bar and names the longest', () => {
    const page = show(steps());
    expect(page.querySelectorAll('[aria-hidden] > i')).toHaveLength(15);
    expect(words(page.querySelector('ol')!)).toBe('Step 418 s14 short steps13 s15 steps went well');
    expect(page.querySelector('ol a')!.getAttribute('href')).toBe('/deployments/dep_1#step-4');
});

it('names a step that failed, however short it was', () => {
    const text = words(show(steps({ status: 'failed' })).querySelector('ol')!);
    expect(text).toContain('Step 15failed0.9 s');
    expect(text).not.toContain('went well');
});

it('shows every step while the deploy runs, and none of them scrolls sideways', () => {
    const list = show(steps({ status: 'running', duration_ms: null })).querySelector('ol')!;
    expect(list.children).toHaveLength(15);
    expect(list.className).not.toContain('overflow-x');
});
