// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';
import type { OldFiles, ServerUpdates, UpdateSource, WaitingUpdate } from '@/types/models';
import { UpdatesRow } from './server/UpdatesRow';
import { OldNames, OlderAgent, RestartOldFiles, ServerUpdatesNote, waitingName } from './ServerUpdates';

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
/** The summary, and a text for each row. */
const shown = (updates: Partial<ServerUpdates>, onFix: (() => void) | undefined = () => {}) => {
    const box = document.createElement('div');
    box.innerHTML = renderToStaticMarkup(<UpdatesRow updates={{ ...fine, ...updates }} onFix={onFix} />);
    // Without the logos, and the full dates for screen readers.
    box.querySelectorAll('time .sr-only, [aria-hidden="true"]').forEach((one) => one.remove());
    const rows = [...box.querySelectorAll('li')].map((row) => row.textContent);
    box.querySelector('ul')?.remove();
    return { summary: box.querySelector('dd')!.textContent, rows };
};
const waits = (kind: WaitingUpdate['kind'], changes: Partial<WaitingUpdate> = {}): WaitingUpdate => ({
    kind,
    packages: 1,
    fix: kind !== 'other' && kind !== 'sokmo',
    installer: kind === 'other' ? 'person' : 'server',
    ...changes,
});
const source = (changes: Partial<UpdateSource>): UpdateSource => ({
    kind: 'nginx',
    name: 'nginx.org',
    read_at: new Date().toISOString(),
    problem: null,
    current: true,
    agent_renews_key: true,
    ...changes,
});
const day = 24 * 60 * 60_000;
const inDays = (days: number) => new Date(Date.now() + days * day).toISOString();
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
    expect(shown({})).toEqual({ summary: 'Up to date', rows: [] });
    // Ordinary updates are no alarm, but they are not hidden either.
    expect(shown({ waiting: [waits('other', { packages: 5 })] })).toEqual({
        summary: 'No security update waits',
        rows: ['5 other packagesInstall them yourselfGet the command for 5 other packages'],
    });
});

it('names what waits and who installs it', () => {
    const { summary, rows } = shown({
        state: 'behind',
        waiting: [
            waits('php', { program: '8.4', release: '8.4.29', packages: 14 }),
            waits('ubuntu_security', { packages: 4 }),
            waits('kernel', { packages: 3 }),
        ],
    });
    // Who cannot wait for the night still gets the command, once.
    expect(summary).toBe('3 updates waitGet the install command');
    expect(rows).toEqual([
        'PHP 8.4.29Installs by itself, within about a day',
        '4 Ubuntu security packagesInstall by themselves, within about a day',
        'Linux kernelInstalls by itself, then needs a restart of the server',
    ]);
    const name = (update: WaitingUpdate) => waitingName(update);
    expect(name(waits('php'))).toBe('1 PHP package');
    expect(name(waits('php', { program: '8.7' }))).toBe('PHP 8.7');
    expect(name(waits('unknown', { packages: 2 }))).toBe('2 packages');
});

it('says which updates wait for a person', () => {
    const caddy = waits('caddy', { release: '2.11.9', installer: 'person' });
    const byHand = 'Caddy 2.11.9Install it yourselfGet the command for Caddy 2.11.9';
    expect(shown({ state: 'behind', waiting: [caddy] })).toEqual({ summary: '1 update waits for you', rows: [byHand] });
    // What needs somebody stands first.
    const both = shown({ state: 'behind', waiting: [waits('php', { release: '8.4.29' }), caddy] });
    expect(both.summary).toBe('2 updates wait, 1 for you');
    expect(both.rows).toEqual([byHand, 'PHP 8.4.29Installs by itself, within about a day']);
    // Who cannot run a command gets none.
    expect(shown({ state: 'behind', waiting: [caddy] }, undefined).rows).toHaveLength(1);
    // The agent is no security fix, and the server installs it.
    expect(shown({ waiting: [waits('sokmo')] })).toEqual({ summary: 'Up to date', rows: [] });
    expect(waitingName(waits('nginx', { release: '1.30.9', packages: 2 }))).toBe('Nginx 1.30.9');
    expect(waitingName(waits('nginx'))).toBe('1 Nginx package');
    expect(renderToStaticMarkup(<ServerUpdatesNote note="by_hand" />)).toContain('updates to install');
});

it('names the held package, explains how to release it and leaves its neighbour alone', () => {
    const held = waits('nginx', { held: 'nginx', installer: 'person', release: '1.30.9' });
    const { rows } = shown({ state: 'behind', waiting: [waits('nginx'), held] });
    expect(rows[0]).toMatch(/^nginx.*on hold/);
    expect(rows[0]).toContain('sudo apt-mark unhold nginx');
    expect(rows[0]).not.toContain('Get the command');
    expect(rows[1]).toBe('1 Nginx packageInstalls by itself, within about a day');
    expect(shown({ state: 'behind', waiting: [held] }).summary).toBe('1 update waits for you');
    const old = waits('nginx', { release: '1.30.9' });
    expect(shown({ state: 'behind', waiting: [old] }).rows).toEqual([
        'Nginx 1.30.9Installs by itself, within about a day',
    ]);
});

it('explains an unnamed hold without offering either install command', () => {
    const blocked = waits('ubuntu_security', { packages: 2, installer: 'person', blocked_by_hold: true });
    const { summary, rows } = shown({ state: 'behind', waiting: [blocked] });
    expect(rows[0]).toContain('on hold');
    expect(rows[0]).not.toMatch(/Get the command|unhold|install .*yourself/i);
    expect(rows[0]).toContain('apt-mark showhold');
    const viewer = renderToStaticMarkup(<UpdatesRow updates={{ ...fine, waiting: [blocked] }} />);
    expect(viewer).toContain('Ask whoever manages the server');
    expect(viewer).not.toContain('apt-mark');
    expect(summary).not.toContain('Get the install command');
    const mixed = shown({ waiting: [blocked, waits('caddy', { installer: 'person' })] });
    expect(mixed.rows[1]).toContain('Get the command for 1 Caddy package');
});

it('says an excluded database still needs someone to install its update after the hold is lifted', () => {
    const held = waits('ubuntu_security', {
        held: 'mariadb-server',
        kept_database: ['mariadb-server'],
        installer: 'person',
    });
    const [row] = shown({ waiting: [held] }).rows;
    expect(row).toContain('sudo apt-mark unhold mariadb-server');
    expect(row).toMatch(/nightly updates/i);
    expect(row).toMatch(/after .*hold.*install .*yourself/i);
    const viewer = renderToStaticMarkup(<UpdatesRow updates={{ ...fine, waiting: [held] }} />);
    expect(viewer).toContain('install the update after lifting the hold');
    expect(viewer).not.toContain('sudo');
});

it('keeps an invalid package name out of the command to lift a hold', () => {
    const held = waits('php', { held: 'php8.5-cli; echo hello', installer: 'person' });
    const [row] = shown({ state: 'behind', waiting: [held] }).rows;
    expect(row).toContain('on hold');
    expect(row).not.toContain('unhold php8.5-cli');
});

it('shows a hold even on the agent and leaves the command to someone who can act', () => {
    const held = waits('sokmo', { held: 'sokmo-agent', installer: 'person' });
    expect(shown({ waiting: [held] }).rows[0]).toContain('sudo apt-mark unhold sokmo-agent');
    const text = renderToStaticMarkup(<UpdatesRow updates={{ ...fine, waiting: [held] }} />);
    expect(text).toContain('on hold');
    expect(text).not.toContain('sudo');
});

it('does not offer an agent upgrade for a key while another hold blocks it', () => {
    const agent = waits('sokmo', { blocked_by_hold: true, installer: 'person' });
    const { rows } = shown({ waiting: [agent], sources: [source({ key_ends_at: inDays(40) })] });
    expect(rows[0]).toContain('Key ends on');
    expect(rows[1]).toContain('on hold');
    expect(rows.join(' ')).not.toContain('Get the command');
});

it('says what to do about a key that ends and a source with a new name', () => {
    const soon = shown({ sources: [source({ key_ends_at: inDays(40) })] });
    expect(soon.summary).toBe('Up to date');
    expect(soon.rows[0]).toMatch(/^NginxKey ends on \d+ \w+( \d+)?Get the command for Nginx$/);
    const unknown = { state: 'unknown', reason: 'source' } as const;
    const ended = { problem: 'signature', current: false, key_ends_at: inDays(-1) } as const;
    // The key is why, so the signature is not named beside it.
    expect(shown({ ...unknown, sources: [source(ended)] }).rows[0]).toMatch(
        /^NginxKey ended on [^·]* · not read since .*Get the command/,
    );
    // The agent has no keys for a source that somebody else set up, also when it is PHP's.
    for (const [kind, name] of [
        ['other', 'example.com'],
        ['php', 'PHP'],
    ] as const) {
        const [row] = shown({
            ...unknown,
            sources: [source({ ...ended, kind, name: 'example.com', agent_renews_key: false })],
        }).rows;
        expect(row).toMatch(new RegExp(`^${name}Key ended on .* · renew it where it came from · not read since`));
        expect(row).not.toContain('Get the command');
    }
    const renamed = source({ problem: 'renamed', current: false });
    expect(shown({ ...unknown, sources: [renamed] }).rows[0]).toMatch(
        /^NginxSource changed its name · not read since .*Get the command/,
    );
});

it('shows everything about a program in its one row', () => {
    const { rows } = shown({
        state: 'unknown',
        reason: 'source',
        waiting: [
            waits('nginx', { release: '1.30.9', installer: 'person' }),
            waits('ubuntu_security', { packages: 4 }),
        ],
        sources: [
            source({ problem: 'unreachable', current: false, key_ends_at: inDays(9) }),
            source({
                kind: 'ubuntu',
                name: 'security.ubuntu.com',
                problem: 'unreachable',
                current: false,
                read_at: null,
            }),
            // apt was busy, and the look before still counts.
            source({ kind: 'mysql', problem: 'busy' }),
        ],
    });
    expect(rows).toHaveLength(2);
    expect(rows[0]).toMatch(
        /^Nginx 1\.30\.9Install it yourself · source does not answer · key ends on .* · not read since/,
    );
    expect(rows[1]).toBe(
        '4 Ubuntu security packagesInstall by themselves, within about a day · source does not answer · never read',
    );
});

it('never claims more than it knows', () => {
    for (const reason of ['silent', 'no_answer', 'plan', 'newer', 'source'] as const) {
        const { summary } = shown({ state: 'unknown', reason, skipped: 2 });
        expect(summary).toMatch(/^Not known./);
        expect(summary).not.toMatch(/up to date|by itself/i);
    }
    expect(shown({ state: 'unknown', reason: 'newer', skipped: 1 }).summary).toContain('1 part of the answer is new');
    // What it did find is listed, so it is not all unknown.
    const some = shown({ state: 'unknown', reason: 'source', waiting: [waits('kernel', { packages: 3 })] });
    expect(some.summary).toContain('May be incomplete');
    expect(some.summary).not.toContain('Not known');
    // Nobody can say that a silent server installs anything, nor who installs a kind of a newer agent.
    const silent = shown({ state: 'unknown', reason: 'silent', waiting: [waits('php', { release: '8.4.29' })] });
    expect(silent.rows).toEqual(['PHP 8.4.29Waits']);
    expect(silent.summary).not.toContain('Get the install command');
    const later = waits('unknown', { packages: 2, installer: null });
    expect(shown({ state: 'unknown', reason: 'newer', waiting: [later] }).rows).toEqual(['2 packagesWait']);
    const dated = source({ read_at: '2026-12-18T04:00:00Z', problem: 'signature', current: false });
    expect(shown({ state: 'unknown', reason: 'source', sources: [dated] }).rows[0]).toMatch(
        /^NginxSource has no valid signature · not read since 18 Dec/,
    );
    // An older agent: only Ubuntu's own number, and what it leaves out.
    const old = (security: number | null) => renderToStaticMarkup(<OlderAgent security={security} />);
    expect(old(3)).toContain('Ubuntu counts 3 security updates');
    expect(old(3)).toContain('PHP and PostgreSQL are not in this number');
    expect(old(0)).toContain('Ubuntu counts no security updates');
    expect(old(null)).toContain('Not known');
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
    expect(renderToStaticMarkup(<ServerUpdatesNote note="waiting" />)).toContain('updates to check');
    // A word from a newer panel, while an old page is still open.
    expect(renderToStaticMarkup(<ServerUpdatesNote note={'later' as never} />)).toBe('');
});

it('names excluded database packages apart from automatic security updates', () => {
    const database = waits('ubuntu_security', { installer: 'person', kept_database: ['mariadb-server'] });
    const { summary, rows } = shown({ state: 'behind', waiting: [waits('ubuntu_security'), database] });
    expect(summary).toBe('2 updates wait, 1 for you');
    expect(rows[0]).toContain('mariadb-server');
    expect(rows[0]).toContain('Sokmo leaves this database alone. Install its updates yourself.');
    expect(rows[0]).not.toContain('by itself');
    expect(rows[1]).toBe('1 Ubuntu security packageInstalls by itself, within about a day');
    const old = waits('ubuntu_security', { installer: null });
    expect(shown({ state: 'behind', waiting: [old] }).rows).toEqual(['1 Ubuntu security packageWaits']);
});
