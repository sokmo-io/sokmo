import { expect, it } from 'vite-plus/test';

import type { SiteRow } from '@/types/models';
import { groupingsOf, groupSites, startsOpen } from './siteGroups';

const projects = [
    { id: 'p1', name: 'Shop' },
    { id: 'p2', name: 'Blog' },
];
const site = (n: number, more: Partial<SiteRow> = {}): SiteRow => ({
    id: `s${n}`,
    name: `site-${n}`,
    domain: `site-${n}.example.com`,
    runtime: 'rust',
    project_id: n % 2 ? 'p1' : 'p2',
    server_id: `w${n % 3}`,
    server_name: `web-${n % 3}`,
    repository: 'acme/shop',
    status: 'up',
    ...more,
});
const many = (count: number, more?: Partial<SiteRow>) => Array.from({ length: count }, (_, n) => site(n, more));

it('has groups from 11 sites, when there are two or more of them', () => {
    expect(groupingsOf(many(10))).toEqual([]);
    expect(groupingsOf(many(11))).toEqual(['project', 'server', 'none']);
    expect(groupingsOf(many(11, { project_id: 'p1' }))).toEqual(['server', 'none']);
    expect(groupingsOf(many(11, { project_id: 'p1', server_id: 'w1' }))).toEqual([]);
});

it('starts with open groups up to 50 sites', () => {
    expect([50, 51].map(startsOpen)).toEqual([true, false]);
});

it('orders groups by name, whatever goes down', () => {
    const names = (sites: SiteRow[]) => groupSites(sites, 'project', projects).map((group) => group.name);
    expect(names(many(12))).toEqual(['Blog', 'Shop']);
    expect(names([site(1, { status: 'down' }), ...many(12)])).toEqual(['Blog', 'Shop']);
});
