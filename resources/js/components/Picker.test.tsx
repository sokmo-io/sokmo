// @vitest-environment happy-dom
import { act, useState } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { Picker, type PickOption } from './Picker';
import { choices, pick, picker } from './pickerTesting';

const few: PickOption[] = [
    { value: 'a', label: 'Always' },
    { value: 'o', label: 'On weekdays', disabled: true },
    { value: 'n', label: 'Never' },
];
const many: PickOption[] = Array.from({ length: 400 }, (_, i) => ({
    value: `s${i}`,
    label: `site-${i}`,
    hint: `${i}.example.com`,
    group: i < 200 ? 'Shops' : 'Blogs',
}));

let root: Root;
const chosen = vi.fn();
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    chosen.mockReset();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

function Example({ options, start, searchable }: { options: PickOption[]; start: string; searchable?: boolean }) {
    const [value, setValue] = useState(start);
    return (
        <form onSubmit={() => chosen('sent')}>
            <Picker
                label="Site"
                name="site"
                value={value}
                options={options}
                placeholder="Choose a site"
                searchable={searchable}
                onChange={(next) => {
                    chosen(next);
                    setValue(next);
                }}
            />
        </form>
    );
}
const show = (options: PickOption[], start = '') => act(() => root.render(<Example options={options} start={start} />));
const open = () => act(() => picker('Site').click());
const list = () => document.querySelector('[role="listbox"]');
const search = () => document.querySelector<HTMLInputElement>('input[type="search"]');
const active = () => {
    const id = list()?.getAttribute('aria-activedescendant');
    return id ? document.getElementById(id)?.querySelector('[title]')?.textContent : null;
};
const press = (key: string) =>
    act(() => {
        document.activeElement!.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }));
    });
function type(words: string) {
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(search(), words);
        search()!.dispatchEvent(new Event('input', { bubbles: true }));
    });
}
const phone = () =>
    vi
        .spyOn(window, 'matchMedia')
        .mockImplementation(
            (query) =>
                ({ matches: query === '(width < 1024px)', addEventListener() {}, removeEventListener() {} }) as never,
        );

it('shows what is chosen and sends it with the form', () => {
    show(few);
    expect(picker('Site').textContent).toBe('Choose a site');
    expect(choices('Site')).toEqual(['Always', 'On weekdays', 'Never']);
    pick('Site', 'Never');
    expect(picker('Site').textContent).toBe('Never');
    expect(document.querySelector<HTMLInputElement>('input[name="site"]')!.value).toBe('n');
    expect(list()).toBeNull();
    pick('Site', 'Never');
    expect(chosen.mock.calls).toEqual([['n']]);
});

it('leaves the search out of a short list, and passes over what cannot be chosen', () => {
    show(few, 'a');
    open();
    expect(search()).toBeNull();
    expect(active()).toBe('Always');
    press('ArrowDown');
    expect(active()).toBe('Never');
    press('ArrowDown');
    expect(active()).toBe('Always');
    press('n');
    expect(active()).toBe('Never');
    pick('Site', 'On weekdays');
    expect(chosen).not.toHaveBeenCalled();
});

it('searches a short list too when a page asks for it, like the branches', () => {
    act(() => root.render(<Example options={few} start="a" searchable />));
    open();
    type('nev');
    expect(active()).toBe('Never');
    press('Enter');
    expect(chosen.mock.calls).toEqual([['n']]);
});

it('finds one of 400 by its name, address or group', () => {
    show(many, 's399');
    open();
    expect(document.activeElement).toBe(search());
    expect(list()!.querySelectorAll('[role="option"]')).toHaveLength(50);
    // The chosen one is there, although the list is cut before it.
    expect(active()).toBe('site-399');
    expect(list()!.textContent).toContain('350 more, type to find one');
    type('321.example');
    expect(list()!.querySelectorAll('[role="option"]')).toHaveLength(1);
    press('Enter');
    expect(chosen.mock.calls).toEqual([['s321']]);
    expect(document.activeElement).toBe(picker('Site'));
    open();
    type('nothing like it');
    expect(list()!.textContent).toBe('No match.');
    press('Enter');
    expect(chosen).toHaveBeenCalledOnce();
});

it('keeps each group together, also when the best matches are of two groups', () => {
    show([
        { value: '1', label: 'api', group: 'Shops' },
        { value: '2', label: 'old-api', group: 'Shops' },
        { value: '3', label: 'api-docs', group: 'Blogs' },
        ...many,
    ]);
    open();
    type('api');
    const rows = Array.from(list()!.children).map(
        (row) => row.querySelector('[title]')?.textContent ?? row.textContent,
    );
    expect(rows).toEqual(['Shops', 'api', 'old-api', 'Blogs', 'api-docs']);
});

it('closes with Escape, Tab, a scroll of the page and a press outside', () => {
    show(few);
    const ways = [
        () => press('Escape'),
        () => press('Tab'),
        () => act(() => void document.dispatchEvent(new Event('scroll'))),
        () => act(() => void document.body.dispatchEvent(new Event('pointerdown', { bubbles: true }))),
    ];
    for (const leave of ways) {
        open();
        expect(picker('Site').getAttribute('aria-expanded')).toBe('true');
        leave();
        expect(picker('Site').getAttribute('aria-expanded')).toBe('false');
    }
    expect(chosen).not.toHaveBeenCalled();
});

it('is a sheet on a phone, and brings up no keyboard before the search is touched', () => {
    phone();
    show(many);
    open();
    const sheet = document.querySelector('dialog[open]')!;
    expect(sheet.querySelector('h2')?.textContent).toBe('Site');
    expect(sheet.contains(search())).toBe(true);
    expect(document.activeElement).not.toBe(search());
    pick('Site', 'site-3');
    expect(chosen.mock.calls).toEqual([['s3']]);
    expect(document.querySelector('dialog[open]')).toBeNull();
});

it('says under the last option what is not in the list, and never offers it', () => {
    act(() => root.render(<Picker label="Site" value="" options={few} note="Two are hidden." onChange={chosen} />));
    open();
    expect(list()!.lastElementChild!.textContent).toBe('Two are hidden.');
    expect(list()!.querySelectorAll('[role="option"]')).toHaveLength(few.length);
});
