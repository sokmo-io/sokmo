import { expect, it } from 'vite-plus/test';

import { follow, type Trail } from './trail';

const isMenu = (path: string) => ['/', '/sites', '/servers', '/deployments'].includes(path);
const stop = (href: string, label = href) => ({ href, label, scroll: 0 });
const go = (trail: Trail | null, from: string, to: string) => follow(trail, stop(from), to, 'a', isMenu);
const back = (trail: Trail) => trail.stops.at(-1)?.href;

const shop = '/sites/01a29dc9-fe1b-7662-a29d-3d07d70e6884';
const blog = '/sites/01a29dc9-fe1b-7662-a29d-3d07d70e6885';
const deploy = '/deployments/01a29dc9-fe1b-7662-a29d-3d07d70e6886';

it('goes back to the page you came from, with its filters', () => {
    expect(back(go(null, '/deployments?status=failed', deploy))).toBe('/deployments?status=failed');
    expect(back(go(null, '/sites?q=shop', shop))).toBe('/sites?q=shop');
});

it('does not swing between two pages', () => {
    const atShop = go(null, '/sites?q=shop', shop);
    const atDeploy = go(atShop, `${shop}?tab=deployments`, deploy);
    expect(back(atDeploy)).toBe(`${shop}?tab=deployments`);
    expect(back(go(atDeploy, deploy, shop))).toBe('/sites?q=shop');
});

it('keeps the way back when you switch to another of the same kind', () => {
    expect(back(go(go(null, '/sites', shop), shop, blog))).toBe('/sites');
});

it('takes the tabs of a server as one page', () => {
    const web = '/servers/01a29dc9-fe1b-7662-a29d-3d07d70e6887';
    const db = '/servers/01a29dc9-fe1b-7662-a29d-3d07d70e6888';
    const atSites = go(go(null, '/servers', web), web, `${web}/sites`);
    expect(back(atSites)).toBe('/servers');
    expect(back(go(atSites, `${web}/sites`, `${db}/sites`))).toBe('/servers');
    const atShop = go(atSites, `${web}/sites`, shop);
    expect(back(atShop)).toBe(`${web}/sites`);
    expect(back(go(atShop, shop, web))).toBe('/servers');
});

it('starts again on a page of the menu, in another team and after a visit it did not see', () => {
    const atShop = go(null, '/sites', shop);
    expect(go(atShop, shop, '/servers').stops).toEqual([]);
    expect(follow(atShop, stop(shop), deploy, 'b', isMenu).stops).toHaveLength(1);
    expect(go(atShop, blog, deploy).stops).toHaveLength(1);
});

it('stays short', () => {
    let trail: Trail | null = null;
    for (let i = 0; i < 50; i++) trail = go(trail, `/page-${i}`, `/page-${i + 1}`);
    expect(trail?.stops).toHaveLength(20);
});
