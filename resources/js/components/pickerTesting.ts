import { act } from 'react';

const isPicker = (element: Element | null) => element?.getAttribute('role') === 'combobox';

/** For tests: the button of the picker with this label. */
export function picker(label: string): HTMLButtonElement {
    const named = Array.from(document.querySelectorAll('label'))
        .filter((element) => element.textContent?.trim() === label)
        .map((element) => document.getElementById(element.htmlFor));
    // A field of an open form goes before a filter of the page behind it.
    const all = [...document.querySelectorAll(`button[role="combobox"][aria-label="${label}"]`), ...named];
    const found = all.findLast(isPicker);
    if (!found) throw new Error(`No picker with the label ${label}`);
    return found as HTMLButtonElement;
}

const rows = () => Array.from(document.querySelectorAll<HTMLElement>('[role="listbox"] [role="option"]'));
const nameOf = (row: HTMLElement) => row.querySelector('[title]')?.textContent ?? '';

/** For tests: what the picker offers, or only what it does not let you choose. */
export function choices(label: string, only: 'all' | 'disabled' = 'all'): string[] {
    act(() => picker(label).click());
    const names = rows()
        .filter((row) => only === 'all' || row.getAttribute('aria-disabled') === 'true')
        .map(nameOf);
    act(() => picker(label).click());
    return names;
}

/** For tests: opens the picker and chooses the item with this name. */
export function pick(label: string, choice: string): void {
    if (picker(label).getAttribute('aria-expanded') === 'false') act(() => picker(label).click());
    const row = rows().find((one) => nameOf(one) === choice);
    if (!row) throw new Error(`${label} does not offer ${choice}, only ${rows().map(nameOf).join(', ')}`);
    act(() => row.click());
}
