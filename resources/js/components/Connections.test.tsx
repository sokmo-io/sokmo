// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import ConnectionsIndex from '@/pages/Connections/Index';
import type { ConnectionsIndexPageProps } from '@/types/pages';

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

const nothing: ConnectionsIndexPageProps = {
    github: { registered: false, installed: false },
    storage: { buckets: 0, untested: 0, failed: [] },
    ai: { apps: 0, tokens: 0, waiting: null, expired: null },
    digitalocean: { connected: false, problem: null },
    can_manage: true,
};

function show(props: Partial<ConnectionsIndexPageProps>) {
    act(() => root.render(<ConnectionsIndex {...nothing} {...props} />));
    return Array.from(document.querySelectorAll('ul[aria-label="Connections"] > li'), (row) => ({
        name: row.querySelector('h2')!.textContent,
        text: row.textContent,
        links: Array.from(row.querySelectorAll('a'), (link) => link.getAttribute('href')),
    }));
}

it('offers one Connect for each thing that is not connected', () => {
    const rows = show({});
    expect(rows.map(({ name }) => name)).toEqual(['GitHub', 'Storage', 'AI clients', 'DigitalOcean']);
    expect(rows.map(({ links }) => links)).toEqual([
        ['/github'],
        ['/storage'],
        ['/agents'],
        ['/servers/create/digitalocean'],
    ]);
    for (const { name, text } of rows) {
        expect(text).toContain('Not connected');
        expect(text).toContain(`Connect ${name}`);
    }
});

it('puts what is broken first, then what is not finished, what works, and the rest', () => {
    const rows = show({
        github: { registered: true, installed: false },
        storage: { buckets: 3, untested: 0, failed: [{ name: 'Uploads', error: 'The bucket does not exist.' }] },
        digitalocean: { connected: true, problem: null },
    });
    expect(rows.map(({ name }) => name)).toEqual(['Storage', 'GitHub', 'DigitalOcean', 'AI clients']);
    expect(rows[0].text).toContain('1 of 3 buckets failed');
    expect(rows[0].text).toContain('Uploads: The bucket does not exist.');
    expect(rows[1].text).toContain('Not installed yet');
    expect(rows[2].text).toContain('Connected');
    expect(rows.slice(0, 3).some(({ text }) => text?.includes('Connect '))).toBe(false);
});

it.each<[string, Partial<ConnectionsIndexPageProps>]>([
    ['1 bucket', { storage: { buckets: 1, untested: 0, failed: [] } }],
    ['1 bucket, not tested', { storage: { buckets: 1, untested: 1, failed: [] } }],
    ['2 of 5 buckets not tested', { storage: { buckets: 5, untested: 2, failed: [] } }],
    ['Failed', { storage: { buckets: 1, untested: 0, failed: [{ name: 'Uploads', error: 'No such key.' }] } }],
    ['2 apps, 1 token', { ai: { apps: 2, tokens: 1, waiting: null, expired: null } }],
    ['Waiting for Editor', { ai: { apps: 0, tokens: 0, waiting: 'Editor', expired: null } }],
    [
        'Not finishedEditor did not collect its key in time',
        { ai: { apps: 1, tokens: 0, waiting: null, expired: 'Editor' } },
    ],
    ['Token refused', { digitalocean: { connected: true, problem: 'Replace the token.' } }],
])('says “%s”', (words, props) => {
    expect(show(props)[0].text).toContain(words);
});

it('leaves out what a role may not open, and offers it no Connect', () => {
    const rows = show({ github: undefined, digitalocean: undefined, can_manage: false });
    expect(rows.map(({ name }) => name)).toEqual(['Storage', 'AI clients']);
    expect(rows.map(({ links }) => links)).toEqual([['/storage'], ['/agents']]);
    expect(rows.some(({ text }) => text?.includes('Connect '))).toBe(false);
});

it('distinguishes a misplaced webhook from an address it could not check', () => {
    const github = { registered: true, installed: true };
    const [away] = show({ github, pushes: 'elsewhere' });
    expect(away.text).toContain('Pushes go elsewhere');
    expect(away.text).not.toMatch(/Connected|Deploys your sites when you push/);
    for (const pushes of ['unknown', 'here', undefined] as const)
        expect(show({ github, pushes })[0].text).toContain('Connected');
});
