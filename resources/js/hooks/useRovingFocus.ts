import { useState, type FocusEvent, type KeyboardEvent } from 'react';

/**
 * Makes a row of controls one tab stop: the arrow keys, Home and End move
 * inside it, Tab leaves it. `start` is the control Tab lands on (the chosen
 * tab or filter). Spread `row` on the container and `item(key)` on each control.
 */
export function useRovingFocus(start: string) {
    const [focused, setFocused] = useState<string | null>(null);
    const stop = focused ?? start;

    function onKeyDown(event: KeyboardEvent<HTMLElement>) {
        const row = event.currentTarget;
        const items = [...row.querySelectorAll<HTMLElement>('[data-roving]:not(:disabled)')].filter((item) =>
            item.checkVisibility(),
        );
        const at = items.indexOf(event.target as HTMLElement);
        if (at < 0 || event.metaKey || event.ctrlKey || event.altKey) return;
        const next = {
            ArrowRight: at + 1,
            ArrowDown: at + 1,
            ArrowLeft: at - 1,
            ArrowUp: at - 1,
            Home: 0,
            End: -1,
        }[event.key];
        if (next === undefined) return;
        event.preventDefault();
        items.at(next % items.length)?.focus();
    }

    return {
        row: {
            onKeyDown,
            onBlur: (event: FocusEvent<HTMLElement>) => {
                if (!event.currentTarget.contains(event.relatedTarget)) setFocused(null);
            },
        },
        item: (key: string) => ({
            'data-roving': '',
            tabIndex: key === stop ? 0 : -1,
            onFocus: () => setFocused(key),
        }),
    };
}
