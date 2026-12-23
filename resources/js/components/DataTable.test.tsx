// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { useTableSort } from '@/hooks/useTableSort';
import { sortRows } from '@/lib/sort';

import { Cell, cellFrom, columnsFrom, DataTable, Row, type Column } from './DataTable';

interface Item {
    name: string;
    size: number | null;
}

const columns: Array<Column<Item>> = [
    { key: 'name', label: 'Name', width: 'minmax(0, 1fr)', value: (item) => item.name },
    { key: 'size', label: 'Size', width: '8rem', value: (item) => item.size, resize: 'test:width-size' },
    { key: 'actions', label: 'Actions', width: '4rem', quiet: true },
];
const items: Item[] = [
    { name: 'site 10', size: 5 },
    { name: 'site 9', size: null },
    { name: 'site 1', size: 40 },
];

function Items() {
    const [sorting, setSorting] = useTableSort('test:sort', columns);
    return (
        <DataTable label="Items" columns={columns} stack="50rem" sorting={sorting} onSort={setSorting}>
            {sortRows(items, columns, sorting).map((item) => (
                <Row key={item.name} className={columnsFrom['50rem']}>
                    <Cell head>{item.name}</Cell>
                    <Cell>{item.size}</Cell>
                    <Cell>
                        <button type="button">Open</button>
                    </Cell>
                </Row>
            ))}
        </DataTable>
    );
}

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() => root.render(<Items />));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    localStorage.clear();
});

const names = () => Array.from(document.querySelectorAll('tbody th'), (cell) => cell.textContent);
const heads = () => Array.from(document.querySelectorAll('thead th'), (head) => head.getAttribute('aria-sort'));
const press = (label: string) =>
    act(() =>
        Array.from(document.querySelectorAll<HTMLButtonElement>('thead button'))
            .find((button) => button.textContent === label)!
            .click(),
    );
const remount = () => {
    act(() => root.render(null));
    act(() => root.render(<Items />));
};

it('is a table to a screen reader, whatever its display', () => {
    const table = document.querySelector('table')!;
    expect(table.getAttribute('role')).toBe('table');
    expect(table.getAttribute('aria-label')).toBe('Items');
    const roles = (selector: string) =>
        Array.from(document.querySelectorAll(selector), (part) => part.getAttribute('role'));
    expect(roles('thead, tbody')).toEqual(['rowgroup', 'rowgroup']);
    expect(roles('thead tr > *')).toEqual(['columnheader', 'columnheader', 'columnheader']);
    expect(roles('tbody tr:first-child, tbody tr:first-child > *')).toEqual(['row', 'rowheader', 'cell', 'cell']);
    expect(document.querySelector('thead')!.textContent).toBe('NameSizeActions');
});

it('puts aria-sort only on the sorted column and goes ascending, descending, own order', () => {
    expect(heads()).toEqual([null, null, null]);
    press('Size');
    expect(heads()).toEqual([null, 'ascending', null]);
    expect(names()).toEqual(['site 10', 'site 1', 'site 9']);
    press('Size');
    expect(heads()).toEqual([null, 'descending', null]);
    expect(names()).toEqual(['site 1', 'site 10', 'site 9']);
    press('Name');
    expect(heads()).toEqual(['ascending', null, null]);
    expect(names()).toEqual(['site 1', 'site 9', 'site 10']);
    press('Name');
    press('Name');
    expect(heads()).toEqual([null, null, null]);
    expect(names()).toEqual(['site 10', 'site 9', 'site 1']);
});

it('remembers the sort, and forgets one that no longer exists', () => {
    press('Size');
    press('Size');
    remount();
    expect(heads()).toEqual([null, 'descending', null]);
    act(() => root.render(null));
    localStorage.setItem('test:sort', 'gone');
    act(() => root.render(<Items />));
    expect(heads()).toEqual([null, null, null]);
});

it('sorts and resizes from the keyboard, with one stop for each', () => {
    const stops = Array.from(document.querySelectorAll<HTMLElement>('thead button, thead [tabindex]'));
    expect(stops.map((stop) => stop.getAttribute('aria-label') ?? stop.textContent)).toEqual([
        'Name',
        'Size',
        'Width of Size',
    ]);
    expect(stops.slice(0, 2).every((stop) => stop.tagName === 'BUTTON' && stop.tabIndex === 0)).toBe(true);
});

it('resizes a column with the keyboard inside its limits and remembers the width', () => {
    const table = () => document.querySelector('table')!;
    const width = () => table().style.getPropertyValue('--width-size');
    const handle = () => document.querySelector<HTMLElement>('[role=separator]')!;
    const key = (name: string) =>
        act(() => void handle().dispatchEvent(new KeyboardEvent('keydown', { key: name, bubbles: true })));
    vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockImplementation(() => Number.parseInt(width()) || 128);

    expect(width()).toBe('');
    key('ArrowLeft');
    expect(width()).toBe('144px');
    key('ArrowRight');
    key('ArrowRight');
    expect(width()).toBe('112px');
    remount();
    expect(width()).toBe('112px');
    expect(handle().getAttribute('aria-valuenow')).toBe('112');
    key('End');
    expect(width()).toBe('640px');
    key('ArrowLeft');
    expect(width()).toBe('640px');
    key('Home');
    key('ArrowRight');
    expect(width()).toBe('64px');
    expect(localStorage.getItem('test:width-size')).toBe('64');
    expect(heads()).toEqual([null, null, null]);
});

it('takes the track of a column away with the column', () => {
    const some: Array<Column<Item>> = [columns[0]!, { key: 'health', label: 'Health', width: '6rem', from: '62rem' }];
    act(() =>
        root.render(
            <DataTable label="Items" columns={some} stack="50rem">
                {null}
            </DataTable>,
        ),
    );

    const { style, className } = document.querySelector('table')!;
    expect(style.getPropertyValue('--columns-all')).toBe('minmax(0, 1fr) 6rem');
    expect(style.getPropertyValue('--columns-fewer')).toBe('minmax(0, 1fr)');
    expect(className).toContain('@max-[62rem]:[--columns:var(--columns-fewer)]');
    expect(Array.from(document.querySelectorAll('th')).at(-1)!.className).toContain(cellFrom['62rem']);
});
