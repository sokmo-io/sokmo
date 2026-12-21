// @vitest-environment happy-dom
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vite-plus/test';

import { Topology, type TopologyLink } from './Topology';

const database = { id: 'db', name: 'db-1' };

function link(site: string, app: string, more: Partial<TopologyLink> = {}): TopologyLink {
    return { site: { id: site, name: site, status: 'up' }, app: { id: app, name: app }, network: 'private', ...more };
}

function render(links: TopologyLink[], linked = false) {
    const container = document.createElement('div');
    container.innerHTML = renderToStaticMarkup(<Topology database={database} links={links} linked={linked} />);
    return container;
}

it('groups the sites by app server and says how each one connects', () => {
    const map = render([
        link('shop', 'app-2', { network: 'public' }),
        link('blog', 'app-1'),
        link('docs', 'app-1', { site: { id: 'docs', name: 'docs', status: 'down' } }),
    ]);
    const servers = [...map.querySelectorAll('ul[aria-label^="App servers"] > li')];
    expect(servers.map((server) => server.querySelector('a')?.textContent)).toEqual(['app-1', 'app-2']);
    expect(servers[0].textContent).toContain('Private network');
    expect(servers[0].querySelectorAll('ul li')).toHaveLength(2);
    expect(servers[0].querySelector('[aria-label="Down"]')).not.toBeNull();
    expect(servers[1].textContent).toContain('Internet, encrypted');
    expect(map.textContent).toContain('3 databases');
});

it('links the database server only away from its own page', () => {
    expect(render([link('shop', 'app-1')]).querySelector('a[href="/servers/db"]')).toBeNull();
    expect(render([link('shop', 'app-1')], true).querySelector('a[href="/servers/db"]')).not.toBeNull();
});

it('says when no site uses the server and counts the sites it leaves out', () => {
    expect(render([]).textContent).toContain('No site uses this server yet.');
    const many = Array.from({ length: 11 }, (_, i) => link(`site-${i}`, 'app-1'));
    expect(render(many).textContent).toContain('and 3 more');
});
