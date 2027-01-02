/*
 * The panel's keyboard model: one registry of single keys ("d", "?", "j")
 * and two-key sequences ("g s"). Pages register what they offer while they
 * are shown; the `?` sheet lists whatever is registered, so it never shows a
 * shortcut that does nothing here. Keys are ignored while typing in a field,
 * with a modifier held (except Shift for "?"), or while a dialog or menu is
 * open. People who use speech control can turn them all off.
 */

export type HotkeyGroup = 'General' | 'Go to' | 'Lists' | 'This site' | 'This page';

export interface Hotkey {
    id: number;
    /** "d", "?", "enter", or a sequence "g s". Lower case. */
    keys: string;
    description: string;
    group: HotkeyGroup;
    run: (event: KeyboardEvent) => void;
    /** Registered but left out of the sheet (e.g. Enter, which the j/k entry explains). */
    hidden?: boolean;
}

const registry = new Map<number, Hotkey>();
const listeners = new Set<() => void>();
let on = true;
let nextId = 1;
let snapshot: Hotkey[] = [];

function changed(): void {
    snapshot = [...registry.values()];
    listeners.forEach((listener) => listener());
}

/** Turns the keys on or off. Off, they do nothing and nothing offers them; ⌘K and ⌘B stay. */
export function setHotkeysOn(next: boolean): void {
    on = next;
    pending = null;
    changed();
}

export function hotkeysOnSnapshot(): boolean {
    return on;
}

export function registerHotkey(hotkey: Omit<Hotkey, 'id'>): () => void {
    const id = nextId++;
    registry.set(id, { ...hotkey, id });
    changed();
    return () => {
        registry.delete(id);
        changed();
    };
}

export function subscribeHotkeys(listener: () => void): () => void {
    listeners.add(listener);
    return () => listeners.delete(listener);
}

export function hotkeysSnapshot(): Hotkey[] {
    return snapshot;
}

/** True when a key press is meant for a text field, not for a shortcut. */
export function isTyping(target: EventTarget | null): boolean {
    if (!(target instanceof HTMLElement)) {
        return false;
    }
    return target.isContentEditable || target.closest('input, textarea, select, [contenteditable="true"]') !== null;
}

function keyName(event: KeyboardEvent): string {
    if (event.key === 'Enter') {
        return 'enter';
    }
    if (event.key === 'Escape') {
        return 'escape';
    }
    return event.key.length === 1 ? event.key.toLowerCase() : event.key.toLowerCase();
}

let pending: { key: string; at: number } | null = null;
const SEQUENCE_MS = 1200;

/** The one keydown handler. Installed once by the layout. */
export function dispatchHotkey(event: KeyboardEvent): void {
    if (!on || event.defaultPrevented || event.metaKey || event.ctrlKey || event.altKey || event.isComposing) {
        return;
    }
    if (isTyping(event.target) || document.querySelector('dialog[open], [role="menu"]:not([inert])')) {
        pending = null;
        return;
    }
    const key = keyName(event);
    // Shift only counts for "?"; Shift+D is not D.
    if (event.shiftKey && key !== '?') {
        return;
    }
    // Enter and Escape on a focused control belong to that control.
    if (
        (key === 'enter' || key === ' ') &&
        event.target instanceof HTMLElement &&
        event.target.closest('a, button, [role="button"], summary')
    ) {
        return;
    }

    // Newest first, so a page's own key wins over a global one.
    const hotkeys = [...registry.values()].reverse();

    if (pending && Date.now() - pending.at < SEQUENCE_MS) {
        const combo = `${pending.key} ${key}`;
        pending = null;
        const match = hotkeys.find((hotkey) => hotkey.keys === combo);
        if (match) {
            event.preventDefault();
            match.run(event);
        }
        return;
    }
    pending = null;

    const match = hotkeys.find((hotkey) => hotkey.keys === key);
    if (match) {
        event.preventDefault();
        match.run(event);
        return;
    }
    if (hotkeys.some((hotkey) => hotkey.keys.startsWith(`${key} `))) {
        pending = { key, at: Date.now() };
    }
}

/** How a key reads in the sheet and in tooltips: "g s" → ["G", "S"]. */
export function keyCaps(keys: string): string[] {
    return keys.split(' ').map((key) => {
        switch (key) {
            case 'enter':
                return '↵';
            case 'escape':
                return 'Esc';
            case ',':
                return ',';
            default:
                return key.length === 1 ? key.toUpperCase() : key;
        }
    });
}

/** "Deploy now (press D)", for a button's title. */
export function withShortcut(label: string, keys: string): string {
    return on ? `${label} (press ${keyCaps(keys).join(' then ')})` : label;
}

/** The aria-keyshortcuts value: "g s" → "G S" is not valid, so sequences are left out. */
export function ariaKeys(keys: string): string | undefined {
    return !on || keys.includes(' ') ? undefined : keyCaps(keys)[0];
}
