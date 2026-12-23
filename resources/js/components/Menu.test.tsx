// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { Menu } from './Menu';

let root: Root;
const deploy = vi.fn();

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    deploy.mockReset();
    root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() =>
        root.render(
            <Menu
                label="More actions for shop"
                items={[
                    { label: 'Deploy now', icon: 'rocket', onSelect: deploy },
                    {
                        label: 'Roll back',
                        icon: 'rollback',
                        detail: 'No previous release.',
                        disabled: true,
                        onSelect: vi.fn(),
                    },
                ]}
            />,
        ),
    );
});

afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

const find = (selector: string) => document.querySelector<HTMLElement>(selector);
const open = (detail: number) =>
    act(() => void find('button')!.dispatchEvent(new MouseEvent('click', { bubbles: true, detail })));

it('marks nothing until a pointer or a key is on an item', () => {
    open(1);
    const item = find('[role=menuitem]')!;
    expect(item.className).not.toContain('bg-selected');
    act(() => void item.dispatchEvent(new MouseEvent('mousemove', { bubbles: true })));
    expect(item.className).toContain('bg-selected');
});

it('marks the first item for someone who opens it with the keyboard', () => {
    open(0);
    expect(find('[role=menuitem]')!.className).toContain('bg-selected');
    expect(document.activeElement?.textContent).toBe('Deploy now');
});

it('is a sheet on a phone, which says why an action is off', () => {
    vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: vi.fn(), removeEventListener: vi.fn() }));
    open(1);
    expect(find('[role=menu]')).toBeNull();
    const [first, second] = document.querySelectorAll<HTMLButtonElement>('dialog[open] li button');
    expect(second.disabled).toBe(true);
    expect(second.textContent).toContain('No previous release.');
    act(() => first.click());
    expect(deploy).toHaveBeenCalledOnce();
    expect(find('dialog[open]')).toBeNull();
});
