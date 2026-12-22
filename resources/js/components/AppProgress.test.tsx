// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { clearToasts, getToasts } from '@/lib/toasts';
import AgentsIndex from '@/pages/Agents/Index';
import type { ConnectedApp } from '@/types/pages';

const polls = vi.hoisted(() => new Map<number, boolean>());
const page = vi.hoisted(() => ({ url: '/agents', flash: {}, props: { team: { id: 'one' } } }));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => page,
    usePoll: (interval: number, request: () => { only: string[] }) => ({
        start: () => polls.set(interval, request().only.join() === 'grants'),
        stop: () => polls.set(interval, false),
    }),
}));

const app: ConnectedApp = {
    id: 'app',
    name: 'Claude Code',
    scope: 'read',
    workspace: 'Studio',
    signed_in_by: 'Maya',
    mine: true,
    state: 'waiting',
    last_used_at: null,
    examples: [],
};

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
    clearToasts();
    polls.clear();
    page.props.team.id = 'one';
});

function show(grants: ConnectedApp[], canManage = true) {
    act(() =>
        root.render(
            <AgentsIndex
                grants={grants}
                tokens={[]}
                sites={[]}
                tools={[]}
                mcp_url="https://panel.test/mcp"
                can_manage={canManage}
            />,
        ),
    );
}
const text = () => document.querySelector('[aria-labelledby=apps-title]')!.textContent;
const toasts = () => getToasts().map(({ kind, message }) => [kind, message]);

it('goes from waiting to connected with examples, and drops them after the first call', () => {
    show([]);
    expect([polls.get(3000), polls.get(10_000)]).toEqual([false, true]);
    show([app]);
    expect(text()).toContain('Waiting for Claude Code');
    expect(text()).not.toContain('Connected·');
    expect([polls.get(3000), polls.get(10_000)]).toEqual([true, false]);
    expect(toasts()).toEqual([]);

    show([{ ...app, state: 'connected', examples: ['Which of my sites are down?'] }]);
    expect(text()).toContain('Ready. Try asking:');
    expect(text()).toContain('Which of my sites are down?');
    expect(text()).not.toContain('Waiting for');
    expect(toasts()).toEqual([['success', 'Claude Code is connected.']]);

    show([{ ...app, state: 'connected', last_used_at: '2026-12-22T10:00:00Z' }]);
    expect(text()).not.toContain('Try asking');
    expect(toasts()).toHaveLength(1);
});

it('says when an app never came back and leads to the setup steps', () => {
    show([app]);
    show([{ ...app, state: 'expired' }]);
    expect(text()).toContain('did not collect its key in time');
    expect(toasts()).toEqual([['warning', 'Claude Code did not finish connecting.']]);
    const button = [...document.querySelectorAll('button')].find((item) => item.textContent === 'Show setup steps')!;
    act(() => button.click());
    expect(document.activeElement?.id).toBe('connect-title');
});

it('raises nothing on load, for another person’s app or after changing workspace, and members do not poll', () => {
    const connected: ConnectedApp = { ...app, state: 'connected' };
    show([connected]);
    show([connected, { ...connected, id: 'theirs', mine: false }]);
    page.props.team.id = 'two';
    show([{ ...connected, id: 'other-team' }]);
    expect(toasts()).toEqual([]);
    show([connected], false);
    expect([...polls.values()]).toEqual([false, false]);
});
