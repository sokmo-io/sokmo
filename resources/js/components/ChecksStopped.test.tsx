// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, expect, it, vi } from 'vite-plus/test';

import { ChecksStopped } from './ChecksStopped';

const polls = vi.hoisted(() => [] as string[][]);
vi.mock('@inertiajs/react', () => ({
    usePoll: (_interval: number, ask: () => { only: string[] }) => ({
        start: () => polls.push(ask().only),
        stop: () => {},
    }),
}));

afterEach(() => document.body.replaceChildren());

async function seen(since: string | null) {
    const place = document.body.appendChild(document.createElement('div'));
    await act(async () => createRoot(place).render(<ChecksStopped since={since} />));
    return place;
}

const line = (place: HTMLElement) => place.querySelector('[role=status]')?.textContent;

it('says since when, and what it means', async () => {
    const stopped = line(await seen('2026-12-19T10:00:00Z'));
    expect(stopped).toMatch(/^Sokmo has not been able to check your sites since .+\. This does not stop a site\./);
    expect(stopped).toContain('no alert comes');
    expect(line(await seen(null))).toMatch(
        /^Sokmo has not been able to check your sites yet\. This does not stop a site\./,
    );
});

it('goes away by itself on a page that asks nothing', async () => {
    polls.length = 0;
    await seen('2026-12-19T10:00:00Z');
    expect(polls).toEqual([['fleet']]);
});

it('shows what to do after a press', async () => {
    const place = await seen('2026-12-19T10:00:00Z');
    const button = place.querySelector<HTMLElement>('[aria-expanded]')!;
    const steps = document.getElementById(button.getAttribute('aria-controls')!)!;
    expect(steps.hidden).toBe(true);
    await act(async () => button.click());
    expect(steps.hidden).toBe(false);
    expect(button.getAttribute('aria-expanded')).toBe('true');
    // A restart of the other services waits for a deploy or a setup that runs.
    expect(steps.textContent).toContain('systemctl restart --no-block cron sokmo-background');
    expect(steps.textContent).not.toContain('sokmo-worker');
});
