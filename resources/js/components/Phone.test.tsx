// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { FilterSheet, PhoneList, SheetRow } from '@/components/Phone';

let box: HTMLDivElement;
let root: Root;

function width(phone: boolean) {
    vi.stubGlobal('matchMedia', () => ({ matches: !phone, addEventListener() {}, removeEventListener() {} }));
}

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    box = document.createElement('div');
    document.body.append(box);
    root = createRoot(box);
});
afterEach(() => {
    act(() => root.unmount());
    box.remove();
    vi.unstubAllGlobals();
});

it('opens the rest of a row in a sheet', () => {
    width(true);
    act(() =>
        root.render(
            <SheetRow title="shop" line="shop.example.com">
                <p>Remove it here</p>
            </SheetRow>,
        ),
    );
    expect(document.body.textContent).not.toContain('Remove it here');
    act(() => box.querySelector('button')!.click());
    expect(document.body.textContent).toContain('Remove it here');
});

it('shows the first rows and the others on request', () => {
    width(true);
    act(() =>
        root.render(
            <PhoneList label="Numbers" noun="number" few={2} rows={[1, 2, 3, 4]}>
                {(row) => <li key={row}>row {row}</li>}
            </PhoneList>,
        ),
    );
    expect(box.querySelectorAll('li')).toHaveLength(2);
    act(() => [...box.querySelectorAll('button')].find((one) => one.textContent?.includes('Show all 4'))!.click());
    expect(box.querySelectorAll('li')).toHaveLength(4);
});

it('keeps filters on the page when there is room and behind one button on a phone', () => {
    const filters = (
        <FilterSheet title="Filter" on={1} summary="One site">
            <input aria-label="Site" />
        </FilterSheet>
    );
    width(false);
    act(() => root.render(filters));
    expect(box.querySelector('input')).not.toBeNull();
    act(() => root.render(null));
    width(true);
    act(() => root.render(filters));
    expect(document.querySelector('input')).toBeNull();
    act(() => box.querySelector('button')!.click());
    expect(document.querySelector('input')).not.toBeNull();
});
