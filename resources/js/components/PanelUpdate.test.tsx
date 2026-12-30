// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { noteLines, stepItems, usePanelUpdate } from './PanelUpdate';
import type { PanelUpdateProgress } from '@/types/pages';

const { answers, reload } = vi.hoisted(() => ({ answers: [] as unknown[], reload: vi.fn() }));
vi.mock('@inertiajs/react', () => ({ Link: 'a', router: { reload }, useForm: vi.fn(), usePage: vi.fn() }));
vi.mock('@/lib/panelHttp', () => ({
    panelJson: async () => {
        const next = answers.shift();
        if (next instanceof Error) throw next;
        return next;
    },
    responseStatus: () => undefined,
}));

const running: PanelUpdateProgress = {
    from_version: 'v0.1.0',
    to_version: 'v0.2.0',
    status: 'running',
    step: 'migrate',
    error: null,
    log: null,
    waiting_for: 0,
    running_version: 'v0.1.0',
    finished_at: null,
};

let root: Root;
let seen: ReturnType<typeof usePanelUpdate>;
function Page({ last }: { last: PanelUpdateProgress | null }) {
    seen = usePanelUpdate(last);
    return null;
}

beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.createElement('div'));
});
afterEach(() => {
    act(() => root.unmount());
    answers.length = 0;
    reload.mockClear();
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

const tick = () => act(() => vi.advanceTimersByTimeAsync(1500));

it('marks the steps around the one that runs or failed', () => {
    const states = (update: Pick<PanelUpdateProgress, 'status' | 'step'>) =>
        stepItems(update).map((item) => item.state);
    expect(states(running)).toEqual(['ok', 'ok', 'ok', 'ok', 'running', 'pending', 'pending']);
    expect(states({ status: 'failed', step: 'health' })).toEqual(['ok', 'ok', 'ok', 'ok', 'ok', 'ok', 'failed']);
    expect(states({ status: 'waiting', step: null })).toEqual(Array(7).fill('pending'));
    expect(states({ status: 'succeeded', step: 'health' })).toEqual(Array(7).fill('ok'));
});

it('shows release notes without their Markdown marks', () => {
    expect(
        noteLines('## What’s new\r\n\r\n- **Faster** `deploys` ([#6](https://example.com/6))\n* One\nThanks'),
    ).toEqual([
        { kind: 'heading', text: 'What’s new' },
        { kind: 'item', text: 'Faster deploys (#6)' },
        { kind: 'item', text: 'One' },
        { kind: 'text', text: 'Thanks' },
    ]);
});

it('shows release notes that have a line separator from another program', () => {
    expect(noteLines('- One\u2028Two\nThree')).toEqual([
        { kind: 'item', text: 'One\u2028Two' },
        { kind: 'text', text: 'Three' },
    ]);
});

it('keeps asking while the panel restarts', async () => {
    act(() => root.render(<Page last={running} />));
    answers.push(new Error('offline'), { ...running, step: 'health' });
    await tick();
    expect(seen.away).toBe(true);
    expect(seen.update?.step).toBe('migrate');
    await tick();
    expect(seen.away).toBe(false);
    expect(seen.update?.step).toBe('health');
});

it('stops asking once the update failed', async () => {
    act(() => root.render(<Page last={running} />));
    answers.push({ ...running, status: 'failed' }, running);
    await tick();
    expect(reload).toHaveBeenCalledOnce();
    await tick();
    expect(answers).toHaveLength(1);
    expect(seen.active).toBe(false);
});

it('asks nothing without an update', async () => {
    act(() => root.render(<Page last={null} />));
    answers.push(running);
    await tick();
    expect(answers).toHaveLength(1);
});
