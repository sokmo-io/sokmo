// @vitest-environment happy-dom
import { act, useState } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { CrumbSwitcher } from '@/components/CrumbSwitcher';
import { Dialog } from '@/components/Dialog';
import { Menu } from '@/components/Menu';
import { Tip } from '@/components/Tip';
import { dispatchHotkey } from '@/lib/hotkeys';

const { visit } = vi.hoisted(() => ({ visit: vi.fn() }));
vi.mock('@inertiajs/react', () => ({ router: { on: () => () => {}, visit } }));

let root: Root;
/** The exits that are running. Empty when the browser has nothing to animate. */
let exits: Array<() => void>;
let animates: boolean;

const find = (selector: string) => document.querySelector<HTMLElement>(selector);
const button = (label: string) =>
    [...document.querySelectorAll<HTMLElement>('button')].find((item) => item.textContent === label)!;
const click = (element: HTMLElement) =>
    act(() => {
        element.focus();
        element.click();
    });
const key = (name: string) =>
    act(() => {
        document.activeElement!.dispatchEvent(new KeyboardEvent('keydown', { key: name, bubbles: true }));
    });
const finishExits = () => act(async () => exits.splice(0).forEach((finish) => finish()));

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    exits = [];
    animates = true;
    HTMLElement.prototype.getAnimations = () =>
        animates ? [{ finished: new Promise<void>((done) => exits.push(done)) } as unknown as Animation] : [];
    root = createRoot(document.body.appendChild(document.createElement('div')));
});

afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    Reflect.deleteProperty(HTMLElement.prototype, 'getAnimations');
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

/** A list with a menu whose items open one shared dialog for the row, then another. */
function Page() {
    const [key, setKey] = useState<{ name: string } | null>(null);
    const [next, setNext] = useState(false);
    return (
        <>
            <Menu
                label="More"
                trigger="More"
                items={[
                    { label: 'Remove', icon: 'link', onSelect: () => setKey({ name: 'laptop' }) },
                    { label: 'Rename', icon: 'link', onSelect: () => {} },
                ]}
            />
            <Dialog open={key !== null} onClose={() => setKey(null)} title={`Remove ${key?.name ?? 'this key'}?`}>
                <p>{key?.name}</p>
                <button type="button" onClick={() => setKey(null)}>
                    Cancel
                </button>
                <button
                    type="button"
                    onClick={() => {
                        setKey(null);
                        setNext(true);
                    }}
                >
                    Next
                </button>
            </Dialog>
            <Dialog open={next} onClose={() => setNext(false)} title="Second">
                <button type="button" data-autofocus>
                    Done
                </button>
            </Dialog>
        </>
    );
}

it('keeps a closing menu inert on screen until its exit ends, with focus back on the trigger', async () => {
    act(() => root.render(<Page />));
    click(button('More'));
    expect(document.activeElement?.textContent).toBe('Remove');

    key('Escape');
    const menu = find('[role=menu]')!;
    expect(document.activeElement).toBe(button('More'));
    expect(menu.hasAttribute('inert')).toBe(true);
    expect(menu.hasAttribute('data-closing')).toBe(true);
    expect(button('More').getAttribute('aria-expanded')).toBe('false');

    await finishExits();
    expect(find('[role=menu]')).toBeNull();
});

it('turns around when it opens again halfway', async () => {
    act(() => root.render(<Page />));
    click(button('More'));
    key('Escape');
    const menu = find('[role=menu]')!;
    click(button('More'));
    await finishExits();
    expect(find('[role=menu]')).toBe(menu);
    expect(menu.hasAttribute('inert')).toBe(false);
    expect(menu.hasAttribute('data-closing')).toBe(false);
    expect(document.activeElement?.textContent).toBe('Remove');
});

it('goes at once when nothing animates', () => {
    animates = false;
    act(() => root.render(<Page />));
    click(button('More'));
    key('Escape');
    expect(find('[role=menu]')).toBeNull();
});

it('keeps what a dialog showed while it closes, and gives focus back first', async () => {
    act(() => root.render(<Page />));
    click(button('More'));
    click(button('Remove'));
    const dialog = find('dialog[open]') as HTMLDialogElement;
    expect(dialog.textContent).toContain('Remove laptop?');

    click(button('Cancel'));
    expect(dialog.open).toBe(false);
    expect(document.activeElement).toBe(button('More'));
    expect(dialog.hasAttribute('inert')).toBe(true);
    expect(dialog.textContent).toContain('Remove laptop?');
    expect(dialog.querySelector('p')?.textContent).toBe('laptop');

    await finishExits();
    expect(dialog.textContent).toBe('');
});

it('opens the next dialog while the first one closes', async () => {
    act(() => root.render(<Page />));
    click(button('More'));
    click(button('Remove'));
    const [first, second] = document.querySelectorAll('dialog');
    click(button('Next'));
    expect([first.open, second.open]).toEqual([false, true]);
    expect(first.textContent).toContain('Remove laptop?');
    expect(document.activeElement).toBe(button('Done'));

    await finishExits();
    expect(first.textContent).toBe('');
    expect(second.open).toBe(true);
    expect(document.activeElement).toBe(button('Done'));
});

it('lets shortcuts work while a menu closes', () => {
    act(() => root.render(<Page />));
    click(button('More'));
    const query = vi.spyOn(document, 'querySelector');
    const blocked = () => {
        dispatchHotkey(new KeyboardEvent('keydown', { key: 'j' }));
        return query.mock.results.at(-1)?.value !== null;
    };
    expect(blocked()).toBe(true);
    key('Escape');
    expect(blocked()).toBe(false);
});

it('gives focus back to the crumb’s button before it opens the chosen page', async () => {
    act(() =>
        root.render(
            <CrumbSwitcher
                label="Switch site"
                placeholder="Find"
                find={() => [{ label: 'Shop', href: '/shop', current: true }]}
            />,
        ),
    );
    const trigger = find('button')!;
    click(trigger);
    expect(document.activeElement).toBe(find('input'));
    key('Enter');
    expect(visit).toHaveBeenCalledWith('/shop');
    expect(document.activeElement).toBe(trigger);
    click(trigger);
    expect(document.activeElement).toBe(find('input'));
});

it.each([
    ['below its trigger when it fits', 100, '', '188px 0px'],
    ['above it near the bottom of the screen', 700, 'calc(100% + 4px)', '188px 200px'],
])('places a menu %s', (_, top, bottom, origin) => {
    vi.stubGlobal('innerHeight', 768);
    vi.stubGlobal('innerWidth', 1024);
    vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockReturnValue(200);
    vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockReturnValue(200);
    vi.spyOn(HTMLElement.prototype, 'offsetLeft', 'get').mockReturnValue(300);
    vi.spyOn(HTMLElement.prototype, 'offsetTop', 'get').mockReturnValue(top + 28);
    vi.spyOn(HTMLButtonElement.prototype, 'getBoundingClientRect').mockReturnValue(new DOMRect(476, top, 24, 24));
    const style = window.getComputedStyle.bind(window);
    vi.spyOn(window, 'getComputedStyle').mockImplementation((element) =>
        element.getAttribute('role') === 'menu' ? ({ position: 'absolute' } as CSSStyleDeclaration) : style(element),
    );
    act(() => root.render(<Page />));
    click(button('More'));
    const menu = find('[role=menu]')!;
    expect(menu.style.bottom).toBe(bottom);
    expect(menu.style.transformOrigin).toBe(origin);
});

it('drops a tooltip without an exit when its trigger scrolls away', () => {
    act(() =>
        root.render(
            <Tip text="Helpful">
                <button>Action</button>
            </Tip>,
        ),
    );
    act(() => button('Action').focus());
    const tip = find('[role=tooltip]')!;
    act(() => {
        window.dispatchEvent(new Event('scroll'));
    });
    expect(tip.style.transition).toContain('none');
});
