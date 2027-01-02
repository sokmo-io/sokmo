// @vitest-environment happy-dom
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';

import { logoOf } from '@/lib/installed';
import type { ServerDetail, ServerInstall, ServerInstalls } from '@/types/models';

import { Installed } from './Installed';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
}));

const nginx = { name: 'Nginx', from: '1.30.1', to: '1.30.2', packages: 1 };
const entry = (more: Partial<ServerInstall> = {}): ServerInstall => ({
    id: 1,
    at: '2026-12-24T06:12:00Z',
    restarted: false,
    automatic: true,
    programs: [nginx],
    more_programs: 0,
    sites: 12,
    stopped: [],
    more_stopped: 0,
    services: [],
    ...more,
});
function show(installs: Partial<ServerInstalls>, ssh_user = 'sokmo') {
    const box = document.createElement('div');
    box.innerHTML = renderToStaticMarkup(
        <Installed server={{ id: 'web', ssh_user } as ServerDetail} installs={{ list: [], more: 0, ...installs }} />,
    );
    return box;
}
const row = (more: Partial<ServerInstall>) => show({ list: [entry(more)] }).querySelector('li')!;

it('says in one line what came and that the sites answered', () => {
    const quiet = row({}).textContent;
    expect(quiet).toContain('Nginx 1.30.1 → 1.30.2');
    expect(quiet).toContain('All 12 sites answered');
    expect(row({ sites: 1 }).textContent).toContain('Its site answered');
    // A database server has no site to ask.
    expect(row({ sites: 0 }).textContent).not.toMatch(/answered/);
    expect(row({ more_programs: 3 }).textContent).toContain('1.30.2 and 3 more');
    const php = { name: 'PHP 8.4', from: '8.4.28', to: '8.4.29', packages: 14 };
    expect(row({ programs: [php] }).querySelector('summary')!.textContent).toContain('PHP 8.4.28 → 8.4.29');
});

it('names the sites that stopped and the services that did not come back', () => {
    const bad = row({
        stopped: [{ name: 'shop', id: 'a' }, { name: 'gone' }],
        services: ['Redis', 'the queue worker of shop'],
    });
    expect(bad.textContent).toContain('2 of 12 sites stopped answering');
    expect(bad.querySelector('a[href="/sites/a"]')?.textContent).toBe('shop');
    expect(bad.querySelectorAll('a')).toHaveLength(1);
    expect(bad.textContent).toContain('Redis and the queue worker of shop');
    expect(row({ services: ['Redis'] }).textContent).toContain('1 service did not come back');
    // The agent counted before a site was added.
    expect(row({ sites: 1, stopped: [{ name: 'a' }, { name: 'b' }] }).textContent).toContain('All 2 sites stopped');
});

it('sorts the stopped sites as people count and shows the first 8', () => {
    const names = (more: Partial<ServerInstall>) => [...row(more).querySelectorAll('a')].map((a) => a.textContent);
    const app = (n: number) => ({ name: `app-${n}`, id: `${n}` });
    expect(names({ stopped: [app(10), app(9), app(2)] })).toEqual(['app-2', 'app-9', 'app-10']);
    const many = { sites: 40, stopped: Array.from({ length: 40 }, (_, n) => app(40 - n)) };
    expect(names(many)).toEqual(Array.from({ length: 8 }, (_, n) => `app-${n + 1}`));
    expect(row(many).querySelector('button')?.textContent).toBe('Show all 40');
    expect(row({ stopped: [app(1)] }).querySelector('button')).toBeNull();
});

it('takes the logo of the first program, and an arrow for a restart', () => {
    const logo = (name: string, restarted = false) => logoOf(entry({ restarted, programs: [{ ...nginx, name }] }));
    expect(['Nginx', 'PHP 8.4', 'PostgreSQL 18', 'Linux kernel', 'libfoo'].map((name) => logo(name))).toEqual([
        'nginx',
        'php',
        'postgresql',
        'ubuntu',
        null,
    ]);
    expect(logo('Nginx', true)).toBeNull();
});

it('opens only what has more to say', () => {
    expect(row({}).querySelector('details')).not.toBeNull();
    const restart = row({ restarted: true, programs: [] });
    expect(restart.querySelector('details')).toBeNull();
    expect(restart.textContent).toContain('The server started again');
});

it('says why it is empty and where older ones are', () => {
    expect(show({}).textContent).toContain('Nothing yet');
    const old = show({ agent_needed: '0.15.0' });
    expect(old.textContent).toContain('from agent 0.15.0 on');
    expect(old.textContent).not.toContain('Nothing yet');
    expect(show({ agent_needed: '0.15.0' }, 'root').querySelector('a[href="/servers/web/access"]')).not.toBeNull();
    expect(show({ list: [entry()], more: 4 }).textContent).toContain('4 older entries in the diary.');
    expect(show({ list: [entry()], more: 100 }).textContent).toContain('100 older entries in the diary.');
    expect(show({ list: [entry()], more: 101 }).textContent).toContain('More than 100 older entries in the diary.');
    const many = show({ list: Array.from({ length: 30 }, (_, id) => entry({ id })) });
    expect(many.querySelectorAll('details')).toHaveLength(10);
    expect(many.textContent).toContain('Show all 30 entries');
});

it('separates sites that stopped from sites the check missed', () => {
    const stopped = Array.from({ length: 30 }, (_, i) => ({ name: `app-${i}` }));
    const partial = row({ sites: 30, stopped, unchecked: 10 });
    expect(partial.querySelector('summary')?.textContent).toContain('30 sites stopped answering');
    expect(partial.textContent).toContain('The check right after it missed 10 sites.');
    expect(partial.textContent).not.toContain('All 30');
    expect(row({ sites: 9, unchecked: 1 }).textContent).not.toContain('All 9');
    for (const unchecked of [1, 10, 400]) {
        const restart = row({ restarted: true, programs: [], sites: 0, unchecked });
        expect(restart.textContent).toContain(
            `The check right after it missed ${unchecked} site${unchecked === 1 ? '' : 's'}.`,
        );
        expect(restart.textContent).not.toMatch(/answered|stopped/);
        expect(restart.querySelector('[data-mark="up"]')).toBeNull();
    }
});
