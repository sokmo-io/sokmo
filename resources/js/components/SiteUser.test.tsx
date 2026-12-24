// @vitest-environment happy-dom
import { act, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { renderToStaticMarkup as render } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';
import { checkUserName, SiteUser, suggestUser } from './SiteUser';

const users = [{ id: 'abc', user: 'store', sites: [{ name: 'Shop', domain: 'shop.test' }] }];
const reserved = ['root', 'postgres', 'admin'];

it('checks the same names and suggests a valid first label with space for the suffix', () => {
    for (const name of [
        'root',
        'postgres',
        'systemd-unit',
        'site_8',
        'pg_monitor',
        'ab',
        'Aaa',
        '1abc',
        '-abc',
        'abc#',
        'a'.repeat(33),
    ]) {
        expect(checkUserName(name, [], reserved)).toBeTruthy();
    }
    expect(checkUserName('abc', ['abc'], reserved)).toBeTruthy();
    expect(checkUserName('a_1-2', [], reserved)).toBeUndefined();
    expect(suggestUser('sokmo-hello', [], reserved)).toBe('sokmo-hello');
    expect(suggestUser('sokmo-hello', ['sokmo-hello', 'sokmo-hello2'], reserved)).toBe('sokmo-hello3');
    expect(suggestUser('site', ['site'], reserved, '_')).toBe('site2');
    expect(suggestUser('', [], reserved)).toBe('app');
    expect(suggestUser('ab', [], reserved)).toBe('app');
    expect(suggestUser('admin', [], reserved)).toBe('admin2');
    expect(suggestUser('a'.repeat(40), ['a'.repeat(32)], reserved)).toBe('a'.repeat(31) + '2');
});

it('shows the name at once, and a warning only for a user that is there already', () => {
    const user = (props: Partial<Parameters<typeof SiteUser>[0]>) =>
        render(<SiteUser name={null} shareWith={null} users={users} hasServer change={vi.fn()} {...props} />);
    const own = user({ name: 'store', error: 'Taken' });
    expect(own).toMatch(/<label[^>]*>Linux user</);
    expect(own).toContain('value="store"');
    expect(own).toContain('Taken');
    expect(own).toContain('Use an existing user');
    expect(own).not.toContain('read each other');
    const shared = user({ shareWith: 'abc' });
    expect(shared).toMatch(/store<span[^>]*> · shop\.test</);
    expect(shared).toContain('SSH access works for all of them');
    expect(shared).toContain('Make a new user');
    expect(shared).not.toContain('user_name');
});

it('says why there is no user to choose, and still offers it', () => {
    const user = (hasServer: boolean, shareWith: string | null, refusal?: string) =>
        render(
            <SiteUser
                name="store"
                shareWith={shareWith}
                users={[]}
                refusal={refusal}
                hasServer={hasServer}
                error="Choose a Linux user"
                change={vi.fn()}
            />,
        );
    expect(user(false, null)).toContain('Use an existing user');
    expect(user(false, '')).toContain('Pick a server to see its users.');
    expect(user(true, '')).toContain('No user on this server can be used yet.');
    expect(user(true, '', 'It works over root.')).toMatch(/It works over root\.<(?!.*No user)/);
    // The reason is enough.
    expect(user(true, '')).not.toContain('Choose a Linux user');
    expect(user(true, '')).toContain('disabled=""');
});

it('lists a user with its sites, is found by each of them, and takes the only one at once', async () => {
    const more = [
        { ...users[0], sites: [...users[0].sites, { name: 'Stock', domain: 'warehouse.test' }] },
        ...Array.from({ length: 8 }, (_, id) => ({
            id: `n${id}`,
            user: `news${id}`,
            sites: [{ name: `News ${id}`, domain: `news${id}.test` }],
        })),
    ];
    const host = document.body.appendChild(document.createElement('div'));
    const root = createRoot(host);
    for (const [list, chosen] of [
        [users, 'abc'],
        [more, ''],
        [[], ''],
    ] as const) {
        const change = vi.fn();
        await act(async () =>
            root.render(<SiteUser name="shop" shareWith={null} users={[...list]} hasServer change={change} />),
        );
        await act(async () => host.querySelector('button')!.click());
        expect(change).toHaveBeenCalledWith(null, chosen);
    }
    await act(async () => root.render(<SiteUser name={null} shareWith="" users={more} hasServer change={vi.fn()} />));
    await act(async () => host.querySelector<HTMLButtonElement>('button[aria-haspopup]')!.click());
    const options = () => [...document.querySelectorAll('[role="option"]')].map((option) => option.textContent);
    expect(options()).toHaveLength(9);
    expect(options()[0]).toContain('shop.test and 1 more site');
    const search = document.querySelector<HTMLInputElement>('input[placeholder="Find a user or a site"]')!;
    await act(async () => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(search, 'warehouse');
        search.dispatchEvent(new Event('input', { bubbles: true }));
    });
    expect(options()).toEqual([expect.stringContaining('store')]);
    await act(async () => root.unmount());
});

it('keeps a typed name when the site gets another one, and an empty field takes the suggestion again', async () => {
    let rename: (site: string) => void = () => {};
    function Form() {
        const [site, setSite] = useState('shop');
        const [typed, setTyped] = useState<string | null>(null);
        rename = setSite;
        const name = typed ?? suggestUser(site, [], reserved);
        return <SiteUser name={name} shareWith={null} users={[]} hasServer={false} change={setTyped} />;
    }
    const host = document.body.appendChild(document.createElement('div'));
    const root = createRoot(host);
    await act(async () => root.render(<Form />));
    const input = host.querySelector('input')!;
    const type = (value: string) =>
        act(async () => {
            Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, value);
            input.dispatchEvent(new Event('input', { bubbles: true }));
        });
    const leave = () => act(async () => input.dispatchEvent(new FocusEvent('focusout', { bubbles: true })));

    await act(async () => rename('blog'));
    expect(input.value).toBe('blog');
    await type('store');
    await act(async () => rename('news'));
    expect(input.value).toBe('store');
    await type('');
    expect(input.value).toBe('');
    await leave();
    expect(input.value).toBe('news');
    await act(async () => root.unmount());
});
