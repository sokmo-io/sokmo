// @vitest-environment happy-dom
import type { ReactNode } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';

import type { ServerDetail, ServerInstall, SiteChange, WhatChanged } from '@/types/models';

import { ChangeRow } from './ChangeRow';
import { Installed } from './server/Installed';
import { WhatChangedCard } from './WhatChangedCard';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
}));

function draw(what: ReactNode) {
    const box = document.createElement('div');
    box.innerHTML = renderToStaticMarkup(what);
    return box;
}
const since = '2026-12-24T06:00:00Z';
const update: SiteChange = {
    kind: 'packages',
    what: 'The server installed Nginx 1.30.2',
    note: null,
    by: null,
    agent: false,
    at: '2026-12-24T05:50:00Z',
    good_minutes: null,
    deployment: null,
    server: 'web',
};
const install: ServerInstall = {
    id: 1,
    at: update.at,
    restarted: true,
    automatic: true,
    programs: [{ name: 'Nginx', from: '1.30.1', to: '1.30.2', packages: 1 }],
    more_programs: 0,
    sites: 2,
    stopped: [],
    more_stopped: 0,
    services: [],
};
const ofSite = (...changes: SiteChange[]) => {
    const changed: WhatChanged = { since, hours: 48, changes, more: 0, sees_updates: true };
    const day = { from: since, at: since, every: 3600, since: null, steps: [], deploys: [] };
    return draw(<WhatChangedCard changed={changed} siteId="shop" pulse={[]} day={day} />);
};
const ofServer = (one: ServerInstall) =>
    draw(<Installed server={{ id: 'web', ssh_user: 'sokmo' } as ServerDetail} installs={{ list: [one], more: 0 }} />);

it('leads to a page, opens, or does neither', () => {
    const link = draw(<ChangeRow icon="rocket" title="Deployed" under="Jo" href="/deployments/a" />);
    expect(link.querySelector('a[href="/deployments/a"]')?.textContent).toBe('DeployedJo');
    expect(link.querySelector('details')).toBeNull();
    const opens = draw(
        <ChangeRow icon="release" title="Nginx" under="yesterday">
            <p>more</p>
        </ChangeRow>,
    );
    expect(opens.querySelector('summary')?.textContent).toBe('Nginxyesterday');
    expect(opens.querySelector('details > p')?.textContent).toBe('more');
    const still = draw(<ChangeRow icon="restart" title="Started again" under="yesterday" />);
    expect(still.querySelector('a, details')).toBeNull();
    // Only a row with more behind it has the arrow.
    expect([link, opens, still].map((box) => box.querySelectorAll('svg').length)).toEqual([2, 2, 1]);
});

it('is the same row in the list of a site and in the list of a server', () => {
    const [site, server] = [ofSite({ ...update, at: '2026-12-23T06:00:00Z' }), ofServer(install)];
    const parts = (box: Element) =>
        ['mark', 'arrow'].map((part) => box.querySelector(`li [data-change=${part}]`)?.getAttribute('class'));
    expect(parts(site).every(Boolean)).toBe(true);
    expect(parts(site)).toEqual(parts(server));
});

it('keeps the words of both lists', () => {
    const site = ofSite(update).querySelector('li')!;
    expect(site.textContent).toBe('10\u00a0min beforeThe server installed Nginx 1.30.2');
    expect(site.querySelector('a')?.getAttribute('href')).toBe('/servers/web/updates');
    expect(ofSite({ ...update, server: null }).querySelector('li a')).toBeNull();
    const server = ofServer(install).querySelector('summary')!;
    expect(server.textContent).toContain('The server started again, with Nginx 1.30.1 → 1.30.2');
    expect(server.textContent).toContain('· by itself');
    expect(server.textContent).toContain('All 2 sites answered');
});

it('marks the change that was just before', () => {
    const [near, far] = [...ofSite(update, { ...update, at: '2026-12-23T06:00:00Z' }).querySelectorAll('li')];
    expect(near.querySelector('.text-attention-fg')).not.toBeNull();
    expect(far.querySelector('.text-attention-fg')).toBeNull();
});
