// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it } from 'vite-plus/test';

import type { DeploymentRow } from '@/types/models';

import { ReleaseTrack } from './ReleaseTrack';

let root: Root;
let host: HTMLElement;
beforeEach(() => {
    host = document.body.appendChild(document.createElement('div'));
    root = createRoot(host);
});
afterEach(() => {
    act(() => root.unmount());
    host.remove();
});

/** The newest first, as the page gets them. */
const deploys = (...statuses: DeploymentRow['status'][]): DeploymentRow[] =>
    statuses.map((status, i) => ({
        id: `run-${i}`,
        release_id: 10 - i,
        sha: `c0ffee${i}`,
        message: `Change ${i}`,
        trigger: 'push',
        actor: 'GitHub',
        status,
        cause: null,
        findings: null,
        restored_healthy: status === 'rolled_back' ? true : null,
        duration_ms: 8000,
        created_at: '2026-12-21T10:00:00Z',
    }));
const show = (deployments: DeploymentRow[], liveRelease?: number, down = false) => {
    act(() => root.render(<ReleaseTrack deployments={deployments} liveRelease={liveRelease} down={down} />));
    return host.textContent ?? '';
};

it('says how the last deploys ended and draws the way back', () => {
    const text = show(deploys('rolled_back', 'succeeded', 'succeeded'), 9);
    expect(text).toContain('2 of the last 3 deploys went live.');
    expect(text).toContain('went back');
    // Oldest on the left.
    expect(text.indexOf('c0ffee2')).toBeLessThan(text.indexOf('c0ffee0'));
    act(() => host.querySelector<HTMLElement>('[role="slider"]')!.focus());
    expect(host.querySelector('[role="slider"]')?.getAttribute('aria-valuetext')?.replaceAll('\u00a0', ' ')).toBe(
        'c0ffee0, Rolled back, Change 0, took 8.0 s',
    );
});

it('draws no way back once a newer deploy went live, nor to a release that is not on the line', () => {
    expect(show(deploys('succeeded', 'rolled_back', 'succeeded'), 10)).not.toContain('went back');
    expect(show(deploys('rolled_back', 'succeeded'), 3)).not.toContain('went back');
});

it('counts a deploy that went live although visitors did not reach it', () => {
    const [newest, ...older] = deploys('failed', 'succeeded', 'failed');
    expect(show([{ ...newest, cause: 'domain' }, ...older], 9)).toContain('2 of the last 3 deploys went live.');
});

it('counts only deploys that ended and waits for two of them', () => {
    expect(show(deploys('running', 'succeeded', 'succeeded'), 9)).toContain('Both deploys went live.');
    expect(show(deploys('running', 'succeeded'), 9)).toBe('');
    expect(show(deploys('failed', 'failed'))).toContain('None of the last 2 deploys went live.');
});

it('does not call a release serving while its site is down', () => {
    const statuses = Array<DeploymentRow['status']>(6).fill('succeeded');
    expect(show(deploys(...statuses), 10)).toContain('Serving');
    const text = show(deploys(...statuses), 10, true);
    expect(text).toContain('Down');
    expect(text).not.toContain('Serving');
});

it('does not say how many went live when nobody knows it of one', () => {
    const [unknown, ...known] = deploys('unknown', 'succeeded', 'succeeded');
    for (const finished_at of [undefined, '2026-12-21T10:01:00Z'])
        expect(show([{ ...unknown!, finished_at }, ...known], 9)).not.toContain('went live');
});
