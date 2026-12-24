// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { choices, pick, picker } from '@/components/pickerTesting';
import Sites from '@/pages/Sites/Index';
import type { NamedExtension, SiteRow } from '@/types/models';
import type { PhpChoices, SitesIndexPageProps } from '@/types/pages';

const get = vi.hoisted(() => vi.fn());
vi.mock('@inertiajs/react', async (original) => {
    const real = await original<typeof import('@inertiajs/react')>();
    return {
        ...real,
        Link: 'a',
        router: { get },
        usePage: () => ({
            props: { team: { id: 'a', name: 'Team' }, teams: [{ id: 'a', name: 'Team', role: 'admin' }], projects: [] },
            component: 'Sites/Index',
            url: '/sites',
        }),
        usePoll: () => ({ start: vi.fn(), stop: vi.fn() }),
    };
});

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    Element.prototype.scrollIntoView = vi.fn();
    get.mockReset();
    window.history.replaceState(null, '', '/sites');
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    window.localStorage.clear();
    window.history.replaceState(null, '', '/');
    vi.unstubAllGlobals();
});

const site = (name: string, more: Partial<SiteRow> = {}) =>
    ({
        id: name,
        name,
        domain: `${name}.example.com`,
        runtime: 'php',
        project_id: 'p1',
        server_id: 'w1',
        server_name: 'web-1',
        repository: 'acme/shop',
        status: 'up',
        ...more,
    }) as SiteRow;
const extension = (id: string, name: string, called = id): NamedExtension => ({
    id,
    called,
    name,
    group: 'data',
    kind: 'optional',
});
const imagick = extension('imagick', 'ImageMagick');
const some: PhpChoices = {
    extensions: [
        { ...extension('gmp', 'GMP'), sites: 1 },
        { ...imagick, sites: 2 },
    ],
    changed: 1,
    standard: 3,
};
function show(sites: SiteRow[], more: Partial<SitesIndexPageProps> = {}) {
    act(() => root.render(<Sites sites={sites} project={null} projects_hint={false} {...more} />));
}
const text = () => (document.body.textContent ?? '').replaceAll('\u00A0', ' ');
const labels = () =>
    [...document.querySelectorAll('button[role="combobox"]')].map((one) => one.getAttribute('aria-label'));
const press = (name: string) =>
    act(() => [...document.querySelectorAll('button')].find((one) => one.textContent === name)!.click());
const asked = () => get.mock.calls.map(([url]) => url as string);

it('offers no PHP filter without PHP sites, or with nothing to tell them apart', () => {
    const many = Array.from({ length: 8 }, (_, n) => site(`site-${n}`));
    show(many, { php_choices: null });
    expect(labels()).not.toContain('PHP extension');
    expect(labels()).not.toContain('PHP values');

    show(many, { php_choices: { extensions: [], changed: 0, standard: 8 } });
    expect(labels()).not.toContain('PHP extension');
    expect(labels()).not.toContain('PHP values');
});

it('asks the server for the sites with an extension and keeps the rest of the address', () => {
    window.history.replaceState(null, '', '/sites?q=site&project=p1');
    show(
        Array.from({ length: 8 }, (_, n) => site(`site-${n}`)),
        { php_choices: some },
    );
    expect(choices('PHP extension')).toEqual(['All sites', 'GMP', 'ImageMagick']);
    pick('PHP extension', 'ImageMagick');
    expect(asked()).toEqual(['/sites?q=site&project=p1&extension=imagick']);
    // The button says it at once, and a second choice does not lose the first.
    expect(picker('PHP extension').textContent).toContain('ImageMagick');
    pick('PHP values', 'Changed');
    expect(asked()[1]).toBe('/sites?q=site&project=p1&extension=imagick&php=changed');
    expect(get.mock.calls[1]![2]).toMatchObject({ preserveState: true, preserveScroll: true, replace: true });
});

it('says in one word on each row what somebody changed', () => {
    const list = [site('one', { php_changed: ['memory'] }), site('two', { php_changed: ['upload', 'time'] })];
    show(list, { php_choices: some, php_filter: { extension: null, values: 'changed' } });
    const rows = () => [...document.querySelectorAll('tbody tr')].map((row) => row.textContent);
    expect(rows()[0]).toContain('memory');
    expect(rows()[1]).toContain('2 values');
    expect(document.querySelector('[title="Changed: upload and time"]')).not.toBeNull();
    show([site('one', { php_changed: ['wait for another server'] })], {
        php_choices: some,
        php_filter: { extension: null, values: 'changed' },
    });
    expect(rows()[0]).toContain('1 value');
    show(list, { php_choices: some, php_filter: { extension: null, values: 'changed' } });
    expect(text()).toContain('2 sites have changed PHP values.');
    // A short list has the filters while one is on.
    expect(labels()).toContain('PHP values');

    show([site('one')], { php_choices: some, php_filter: { extension: imagick, values: 'standard' } });
    expect(rows()[0]).not.toContain('ImageMagick');
    expect(text()).toContain('1 site uses ImageMagick and has standard PHP values.');
});

it('takes both filters off in one visit when nothing matches', () => {
    window.history.replaceState(null, '', '/sites?extension=imagick&php=changed&q=x');
    show([], { php_choices: some, php_filter: { extension: imagick, values: 'changed' } });
    expect(text()).toContain('No matching sites');
    press('Clear the filters');
    expect(asked()).toEqual(['/sites']);
});
