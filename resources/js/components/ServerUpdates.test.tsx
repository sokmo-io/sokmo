// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';
import type { OldFiles, ServerUpdates } from '@/types/models';
import { OldNames, RestartOldFiles, ServerUpdatesNote, UpdatesSummary, waitingName } from './ServerUpdates';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
}));

const fine: ServerUpdates = {
    state: 'up_to_date',
    looked_at: new Date(Date.now() - 40 * 60_000).toISOString(),
    sources: [],
    waiting: [],
    old_files: [],
    skipped: 0,
    agent_needed: '0.13.0',
    reloads_started: true,
};
const text = (updates: Partial<ServerUpdates>, security?: number | null) => {
    const box = document.createElement('div');
    box.innerHTML = renderToStaticMarkup(<UpdatesSummary updates={{ ...fine, ...updates }} security={security} />);
    return box.textContent;
};
const site = (name: string, kind: OldFiles['kind'] = 'site', php = false): OldFiles => ({
    kind,
    name,
    site_id: name,
    php,
});

beforeEach(() => vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true));
afterEach(() => {
    document.body.replaceChildren();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
});

it('says up to date, and leaves the time to the top of the card', () => {
    expect(text({})).toBe('Up to date');
    // Ordinary updates are no alarm, but they are not hidden either.
    const others = text({ waiting: [{ kind: 'other', packages: 5 }] });
    expect(others).toContain('No security update waits');
    expect(others).toContain('5 other packages');
    expect(others).not.toContain('Up to date');
});

it('names what waits and who installs it', () => {
    const waits = text({
        state: 'behind',
        waiting: [
            { kind: 'php', program: '8.4', release: '8.4.29', packages: 14 },
            { kind: 'postgresql', program: '18', release: '18.8', packages: 2 },
            { kind: 'kernel', packages: 3 },
        ],
    });
    for (const part of ['PHP 8.4.29', 'PostgreSQL 18.8', 'Linux kernel', 'by itself', 'works after a restart']) {
        expect(waits).toContain(part);
    }
    expect(waitingName({ kind: 'php', packages: 1 })).toBe('1 PHP package');
    expect(waitingName({ kind: 'php', program: '8.7', packages: 1 })).toBe('PHP 8.7');
    expect(waitingName({ kind: 'unknown', packages: 2 })).toBe('2 packages');
});

it('never claims more than it knows', () => {
    for (const reason of ['silent', 'no_answer', 'plan', 'newer', 'source'] as const) {
        const unknown = text({ state: 'unknown', reason, skipped: 2 });
        expect(unknown).toContain('Not known');
        expect(unknown).not.toMatch(/up to date|by itself/i);
    }
    expect(text({ state: 'unknown', reason: 'newer', skipped: 1 })).toContain('1 part of the answer is new');
    // What it did find is listed, so it is not all unknown.
    const some = text({ state: 'unknown', reason: 'source', waiting: [{ kind: 'kernel', packages: 3 }] });
    expect(some).toContain('May be incomplete');
    expect(some).not.toContain('Not known');
    const source = text({
        state: 'unknown',
        reason: 'source',
        sources: [
            {
                kind: 'php',
                name: 'packages.sury.org',
                read_at: '2026-12-18T04:00:00Z',
                problem: 'signature',
                current: false,
            },
        ],
    });
    expect(source).toMatch(/could not read packages\.sury\.org since 18 Dec.*: its signature is not valid\./);
    // An older agent: only Ubuntu's own number, and what it leaves out.
    const old = text({ state: 'unknown', reason: 'agent' }, 3);
    expect(old).toContain('Ubuntu counts 3 security updates');
    expect(old).toContain('PHP and PostgreSQL are not in this number');
    expect(text({ state: 'unknown', reason: 'agent' }, 0)).toContain('Ubuntu counts no security updates');
    expect(text({ state: 'unknown', reason: 'agent' }, null)).toMatch(/^Not known/);
});

it('names a few sites and counts the rest', () => {
    const box = document.createElement('div');
    box.innerHTML = renderToStaticMarkup(
        <OldNames rows={['api', 'search', 'mail', 'wiki', 'stock'].map((name) => site(name))} />,
    );
    expect(box.textContent).toBe('api, search, mail and 2 more');
    expect(box.querySelector('a[href="/sites/api"]')).not.toBeNull();
});

it('says that a PHP site can reload also when only a service is named', () => {
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    const rows: OldFiles[] = [{ kind: 'service', name: 'redis-server.service', php: false }];
    const show = (started: boolean) =>
        act(() => root.render(<RestartOldFiles serverId="one" serverName="web" rows={rows} started={started} />));
    show(true);
    act(() => document.querySelector<HTMLButtonElement>('button')!.click());
    expect(document.querySelector('dialog')!.textContent).toContain('started during an installation, they reload.');
    // An older agent does not know when a site started.
    show(false);
    expect(document.querySelector('dialog')!.textContent).toContain(
        'If the web processes of a PHP site use old files, they reload.',
    );
    act(() => root.unmount());
});

it('restarts only what can restart, after saying what that does', () => {
    const post = vi.spyOn(router, 'post').mockImplementation(() => {});
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    const show = (rows: OldFiles[]) =>
        act(() => root.render(<RestartOldFiles serverId="one" serverName="web" rows={rows} started />));
    show([site('api'), { kind: 'postgresql', name: 'postgresql@18-main.service', php: false }]);
    expect(document.querySelector('button')).toBeNull();
    show([site('shop', 'php_site', true), { kind: 'service', name: 'redis-server.service', php: false }]);
    act(() => document.querySelector<HTMLButtonElement>('button')!.click());
    const dialog = document.querySelector('dialog')!;
    expect(dialog.textContent).toContain('Restart 1 PHP site and 1 service on web?');
    expect(dialog.textContent).toContain(
        'If the web processes of a PHP site use old files or started during an installation, they reload. Requests may finish for up to 10 seconds. Longer ones are cut off.',
    );
    expect(dialog.textContent).toContain('Rust and Go sites and PostgreSQL stay as they are.');
    const confirm = [...dialog.querySelectorAll('button')].find((button) => button.textContent?.startsWith('Restart'));
    act(() => confirm!.click());
    expect(post).toHaveBeenCalledWith('/servers/one/maintenance', { operation: 'restart_services' }, expect.anything());
    act(() => root.unmount());
});

it('adds nothing to a list when all is fine', () => {
    expect(renderToStaticMarkup(<ServerUpdatesNote />)).toBe('');
    expect(renderToStaticMarkup(<ServerUpdatesNote note={null} />)).toBe('');
    expect(renderToStaticMarkup(<ServerUpdatesNote note="waiting" />)).toContain('updates wait');
    // A word from a newer panel, while an old page is still open.
    expect(renderToStaticMarkup(<ServerUpdatesNote note={'later' as never} />)).toBe('');
});
