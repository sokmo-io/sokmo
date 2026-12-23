// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { dispatchHotkey } from '@/lib/hotkeys';
import Sites from '@/pages/Sites/Index';
import type { SiteRow } from '@/types/models';
import type { SitesIndexPageProps } from '@/types/pages';

const props = vi.hoisted(() => ({
    team: { id: 'a', name: 'Team' },
    teams: [{ id: 'a', name: 'Team', role: 'admin' }],
    projects: [
        { id: 'p1', name: 'Shop' },
        { id: 'p2', name: 'Blog' },
    ],
}));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => ({ props, component: 'Sites/Index', url: '/sites' }),
    usePoll: () => ({ start: vi.fn(), stop: vi.fn() }),
}));

let root: Root;
function mount() {
    root = createRoot(document.body.appendChild(document.createElement('div')));
}
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    Element.prototype.scrollIntoView = vi.fn();
    mount();
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    window.localStorage.clear();
    window.history.replaceState(null, '', '/');
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

const pad = (n: number) => String(n).padStart(3, '0');
const site = (n: number, more: Partial<SiteRow> = {}): SiteRow => ({
    id: `s${n}`,
    name: `site-${pad(n)}`,
    domain: `site-${pad(n)}.example.com`,
    runtime: 'rust',
    project_id: n % 2 ? 'p1' : 'p2',
    server_id: `w${n % 3}`,
    server_name: `web-${n % 3}`,
    repository: 'acme/shop',
    status: 'up',
    ...more,
});
const many = (count: number) => Array.from({ length: count }, (_, n) => site(n));

function show(sites: SiteRow[], more: Partial<SitesIndexPageProps> = {}) {
    act(() => root.render(<Sites sites={sites} project={null} projects_hint={false} {...more} />));
}
const all = <T extends Element = HTMLElement>(selector: string) => [...document.querySelectorAll<T>(selector)];
const heads = () => all<HTMLButtonElement>('h2 button[aria-expanded]');
const headTexts = () => heads().map((head) => head.textContent);
const openHeads = () => heads().map((head) => head.getAttribute('aria-expanded') === 'true');
const rows = () => all('tbody tr').length;
const look = () => all('#look-title + ul li').map((line) => line.textContent);
const press = (key: string) => act(() => dispatchHotkey(new KeyboardEvent('keydown', { key })));
const button = (label: string) => all<HTMLButtonElement>('button').find((b) => b.textContent?.startsWith(label))!;
function search(words: string) {
    const input = document.querySelector<HTMLInputElement>('input[type=search]')!;
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, words);
        input.dispatchEvent(new Event('input', { bubbles: true }));
    });
}
const groupPicker = () => all('[role=combobox][aria-label=Groups]')[0];

it('stays one flat list without a group control up to 10 sites', () => {
    show(many(10));
    expect([heads().length, rows(), groupPicker()]).toEqual([0, 10, undefined]);
});

it('opens the groups up to 50 sites and closes them above', () => {
    show(many(50));
    expect(headTexts()).toEqual(['Blog, 25 sites', 'Shop, 25 sites']);
    expect([openHeads(), rows()]).toEqual([[true, true], 50]);
    show(many(51));
    expect([openHeads(), rows()]).toEqual([[false, false], 0]);
});

it('filters by framework only when there is more than one', () => {
    const picker = () => all('[role=combobox][aria-label=Framework]')[0];
    show(many(12));
    expect(picker()).toBeUndefined();
    const mixed = many(12).map((row, n) => ({ ...row, runtime: n < 3 ? ('php' as const) : row.runtime }));
    show(mixed);
    expect(picker().textContent).toBe('All frameworks');
    act(() => root.unmount());
    // A link brings the filter, also to a short list and to one of a single kind.
    window.history.replaceState(null, '', '/sites?kind=php');
    mount();
    show(mixed);
    expect(picker().textContent).toMatch(/Laravel PHP$/);
    expect(rows()).toBe(3);
    expect(all('button').some((one) => one.textContent === 'All3')).toBe(true);
    show(many(4));
    expect([Boolean(picker()), rows()]).toEqual([true, 0]);
    act(() => button('Clear the filters').click());
    expect([picker(), rows(), window.location.search]).toEqual([undefined, 4, '']);
});

it('says the language of a site beside its name when its icon does not', () => {
    show([site(1, { runtime: 'php', favicon_url: '/favicons/1' }), site(2)]);
    const marks = all('[title="Laravel PHP"] svg, [title="Laravel for Rust"] svg');
    expect(marks).toHaveLength(1);
    expect(all('[title="Laravel for Rust"]')[0].textContent).toBe('Laravel for Rust');
});

it('groups by server when all sites have one project', () => {
    show(many(60).map((row) => ({ ...row, project_id: 'p1' })));
    expect(headTexts()).toEqual(['web-0, 20 sites', 'web-1, 20 sites', 'web-2, 20 sites']);
});

it('follows the address first and then the choice on this device', () => {
    window.localStorage.setItem('sokmo:sites-grouping', 'none');
    show(many(60));
    expect([heads().length, rows()]).toEqual([0, 60]);
    act(() => root.unmount());
    window.history.replaceState(null, '', '/sites?group=server');
    mount();
    show(many(60));
    expect(heads()).toHaveLength(3);
});

it('keeps a group in its place when a site goes down', () => {
    show(many(60));
    show([site(59, { status: 'down' }), ...many(59)]);
    expect(headTexts()).toEqual(['Blog, 30 sites', 'Shop, 30 sites, 1 down']);
});

it('remembers which groups are open', () => {
    show(many(60));
    act(() => heads()[1].click());
    expect([openHeads(), rows()]).toEqual([[false, true], 30]);
    act(() => root.unmount());
    mount();
    show(many(60));
    expect(openHeads()).toEqual([false, true]);
});

it('shows 50 sites of a large group and the others on demand', () => {
    show(many(140));
    act(() => heads()[0].click());
    expect(rows()).toBe(50);
    act(() => button('Show all 70 sites').click());
    expect(rows()).toBe(70);
    // The first row that was not there before: they go by server, then name.
    expect(document.activeElement?.textContent).toContain('site-020');
});

it('searches in closed groups, hides the ones without a match and counts the matches', () => {
    show(many(140));
    search('site-013');
    expect([headTexts(), openHeads(), rows()]).toEqual([['Shop, 1 site'], [true], 1]);
    search('');
    expect(openHeads()).toEqual([false, false]);
});

it('shows the best few of each group when a search finds many', () => {
    show(many(140));
    search('example');
    expect([headTexts(), rows()]).toEqual([['Blog, 70 sites', 'Shop, 70 sites'], 10]);
});

it('reads the filters from the address after going back', () => {
    window.history.replaceState(null, '', '/sites?q=site-013');
    show(many(140));
    expect([document.querySelector<HTMLInputElement>('input[type=search]')!.value, rows()]).toEqual(['site-013', 1]);
});

it('selects a whole closed group', () => {
    show(many(60));
    act(() => button('Select').click());
    act(() => document.querySelector<HTMLInputElement>('[aria-label="Select 30 sites of Shop"]')!.click());
    expect(document.body.textContent).toContain('30 selected');
    expect(openHeads()).toEqual([false, false]);
});

it('goes through group lines and open rows with J, K and Enter', () => {
    const visit = vi.spyOn(router, 'visit').mockImplementation(() => {});
    const active = () => document.querySelector('[data-kbd-active]')?.textContent;
    show(many(60));
    press('j');
    expect(active()).toBe('Blog, 30 sites');
    press('Enter');
    expect(openHeads()).toEqual([true, false]);
    press('j');
    expect(active()).toContain('site-000');
    press('Enter');
    expect(visit).toHaveBeenCalledWith('/sites/s0');
});

it('names what needs a look above the groups, but not while filtering', () => {
    const sites = many(60).map((row, n) => (n === 7 ? { ...row, status: 'down' as const } : row));
    show(sites, { unreachable_servers: [{ id: 'w0', name: 'web-0', since: '2026-12-22T00:00:00Z' }] });
    expect(look()).toHaveLength(2);
    expect(look()[0]).toContain('web-0 does not answer20 sites affected');
    expect(look()[1]).toContain('site-007 is downon web-1');
    search('site');
    expect(look()).toEqual([]);
});

it('stops after eight lines and links to the sites that are down', () => {
    const sites = Array.from({ length: 60 }, (_, n) =>
        site(n, { server_id: `w${n}`, server_name: `web-${n}`, status: n < 12 ? 'down' : 'up' }),
    );
    show(sites);
    expect(look()).toHaveLength(9);
    const rest = all<HTMLAnchorElement>('#look-title + ul a').at(-1)!;
    expect([rest.textContent, rest.getAttribute('href')]).toEqual([
        'Show all 12 sites that are down',
        '/sites?status=down',
    ]);
});

it('survives a poll that adds a site to a server that needs a look', () => {
    const down = (n: number) => site(n, { status: 'down', server_id: 'w1', server_name: 'web-1' });
    const unreachable = [{ id: 'w0', name: 'web-0', since: '2026-12-22T00:00:00Z' }];
    show([...many(60), down(61)], { unreachable_servers: unreachable });
    show([...many(60), down(61), down(62), down(63)], { unreachable_servers: unreachable });
    expect(look()[1]).toContain('3 sites on web-1 are down');
});

it('shows exactly the sites that a line of the Overview counts', () => {
    const answered = (code: number) => ({ at: 0, ms: [null], codes: { 0: code } });
    const sites = many(12).map((row, n) => {
        if (n < 3) return { ...row, status: 'down' as const, pulse: answered(502) };
        if (n === 3) return { ...row, status: 'down' as const, pulse: answered(0), after_deploy: true };
        return row;
    });
    for (const [status, count] of [
        ['answer-502', 3],
        ['answer-0', 1],
        ['after-deploy', 1],
        ['problem', 4],
    ] as const) {
        act(() => root.unmount());
        window.history.replaceState(null, '', `/sites?group=none&status=${status}`);
        mount();
        show(sites);
        expect([status, rows()]).toEqual([status, count]);
    }
});

it('says that a short list is filtered, and shows all of it with one press', () => {
    const sites = [site(0, { status: 'down' }), site(1, { worker_failed: true }), site(2)];
    show(sites);
    expect(document.querySelector('input[type=search]')).toBeNull();
    for (const [status, label] of [
        ['down', 'Down'],
        ['worker-stopped', 'Queue workers stopped'],
    ]) {
        act(() => root.unmount());
        window.history.replaceState(null, '', `/sites?status=${status}`);
        mount();
        show(sites);
        expect([rows(), button(label).getAttribute('aria-pressed')]).toEqual([1, 'true']);
        act(() => button('All3').click());
        expect([rows(), document.querySelector('input[type=search]')]).toEqual([3, null]);
    }
});

it('keeps the order in reach on a phone, where the rows have no heads', () => {
    show(many(12));
    expect(document.querySelector('[role=combobox][aria-label=Order]')).toBeNull();
    act(() => root.unmount());
    vi.stubGlobal('matchMedia', () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
    mount();
    window.history.replaceState(null, '', '/sites?group=none');
    show(many(12).map((row, n) => ({ ...row, response_ms: 100 + n })));
    expect(all('thead button')).toHaveLength(0);
    act(() => button('Filter').click());
    act(() => all('[role=combobox][aria-label=Order]')[0].click());
    const slowest = all('[role=option]').find((option) => option.textContent === 'Response, slowest first')!;
    act(() => slowest.click());
    expect(all('tbody tr')[0].textContent).toContain('site-011');
});

it('has the filters in a sheet on a phone, and says below the search which ones are on', () => {
    act(() => root.unmount());
    vi.stubGlobal('matchMedia', () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
    mount();
    const chips = () => all('[aria-label="Filters that are on"] button').map((chip) => chip.textContent);
    show(many(12).map((row, n) => ({ ...row, runtime: n < 3 ? ('php' as const) : row.runtime })));
    expect([chips(), all('dialog [aria-pressed]').length]).toEqual([[], 0]);
    act(() => button('Filter').click());
    act(() =>
        all('dialog [aria-pressed]')
            .find((tile) => tile.textContent === 'Up12')!
            .click(),
    );
    act(() => all('[role=combobox][aria-label=Framework]')[0].click());
    act(() =>
        all('[role=option]')
            .find((option) => option.textContent?.includes('Laravel PHP'))!
            .click(),
    );
    expect([chips(), rows()]).toEqual([['Up', 'PHPLaravel PHP'], 3]);
    expect(button('Show 3 sites')).toBeDefined();
    act(() => all('[aria-label="Take off the filter Up"]')[0].click());
    expect(window.location.search).toBe('?kind=php');
    act(() => button('Clear').click());
    expect([chips(), rows()]).toEqual([[], 12]);
});
