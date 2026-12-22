import { ActionBar } from '@/components/ActionBar';
import { useSyncExternalStore } from 'react';

import { useHotkeysOn, useRegisteredHotkeys } from '@/hooks/useHotkeys';
import { usePersistentChoice } from '@/hooks/usePersistentChoice';
import type { Hotkey, HotkeyGroup } from '@/lib/hotkeys';

import { CheckboxCard } from './Checkbox';
import { useShortcutLabel } from './CommandPalette';
import { Dialog } from './Dialog';
import { ShowFirstRun } from './FirstRun';
import { Kbd, Keys } from './Kbd';

const choices = ['on', 'off'] as const;

/** Whether this browser runs the single-key shortcuts. */
export function useShortcutsChoice() {
    return usePersistentChoice('sokmo:shortcuts', choices, 'on');
}

let open = false;
const listeners = new Set<() => void>();

export function setShortcutSheet(next: boolean): void {
    open = next;
    listeners.forEach((listener) => listener());
}

function useSheetOpen(): boolean {
    return useSyncExternalStore(
        (listener) => {
            listeners.add(listener);
            return () => listeners.delete(listener);
        },
        () => open,
        () => false,
    );
}

const order: HotkeyGroup[] = ['General', 'Go to', 'This site', 'This page', 'Lists'];

/** `?`: every shortcut that works on this page, by group. */
export function ShortcutSheet() {
    const isOpen = useSheetOpen();
    const hotkeys = useRegisteredHotkeys();
    const palette = useShortcutLabel();
    const on = useHotkeysOn();
    const [, setChoice] = useShortcutsChoice();

    // One row per key: a page's key hides a global one with the same keys.
    const seen = new Set<string>();
    const shown: Hotkey[] = [];
    for (const hotkey of [...hotkeys].reverse()) {
        if (!hotkey.hidden && !seen.has(hotkey.keys)) {
            seen.add(hotkey.keys);
            shown.push(hotkey);
        }
    }

    const groups = order
        .map((group) => ({
            group,
            rows: (on ? shown : []).filter((hotkey) => hotkey.group === group).sort((a, b) => a.id - b.id),
        }))
        .filter(({ group, rows }) => rows.length > 0 || (group === 'General' && palette));

    return (
        <Dialog
            open={isOpen}
            onClose={() => setShortcutSheet(false)}
            title="Keyboard shortcuts"
            description={
                on
                    ? 'Single keys work anywhere outside a text field. For “G then S”, press G, let go, then S.'
                    : 'Single-key shortcuts are off in this browser.'
            }
            className="w-[min(560px,calc(100vw-2rem))]"
        >
            <div className="grid grid-cols-1 gap-x-8 gap-y-5 sm:grid-cols-2">
                {groups.map(({ group, rows }) => (
                    <section key={group} aria-label={group} className="flex flex-col gap-1">
                        <h3 className="lbl pb-1.5">{group}</h3>
                        <dl className="flex flex-col">
                            {group === 'General' && palette && (
                                <div className="flex min-h-8 items-center justify-between gap-4 border-b border-line last:border-0">
                                    <dt className="text-[12.5px] text-fg-2">Search and run</dt>
                                    <dd className="flex gap-1">
                                        {palette.split(/(?=K)/).map((cap) => (
                                            <Kbd key={cap}>{cap.trim()}</Kbd>
                                        ))}
                                    </dd>
                                </div>
                            )}
                            {rows.map((hotkey) => (
                                <div
                                    key={hotkey.id}
                                    className="flex min-h-8 items-center justify-between gap-4 border-b border-line last:border-0"
                                >
                                    <dt className="text-[12.5px] text-fg-2">{hotkey.description}</dt>
                                    <dd>
                                        <Keys keys={hotkey.keys} />
                                        <span className="sr-only">
                                            {hotkey.keys.toUpperCase().replace(' ', ' then ')}
                                        </span>
                                    </dd>
                                </div>
                            ))}
                        </dl>
                    </section>
                ))}
            </div>
            <ShowFirstRun
                onShown={() => setShortcutSheet(false)}
                className="rounded-md border border-line px-3 py-2.5"
            />
            <CheckboxCard
                checked={on}
                onCheckedChange={(checked) => setChoice(checked ? 'on' : 'off')}
                label="Use single-key shortcuts"
                description="Turn this off if you use speech control or press keys by accident."
                className="text-[12.5px]"
            />
            <ActionBar>
                <button
                    type="button"
                    data-autofocus
                    onClick={() => setShortcutSheet(false)}
                    className="ui-press trim-text h-8 rounded-md border border-line-strong/70 bg-subtle px-3 text-[12.5px] font-medium hover:border-line-strong hover:bg-raised light:bg-panel pointer-coarse:h-10"
                >
                    Close
                </button>
            </ActionBar>
        </Dialog>
    );
}
