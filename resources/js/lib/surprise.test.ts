import { describe, expect, it } from 'vite-plus/test';

import { apart, calmest, families, surprise } from './surprise';
import { derive, menuLook, parseTheme, printTheme, toOklch, type Theme } from './theme';
import { freeName } from './themeFile';

let seed = 943;
/** The same themes in every run. */
const chance = () => (seed = (seed * 48271) % 2147483647) / 2147483647;

// That each one can be read is with the other themes, in theme.test.ts.
describe('a theme at random', () => {
    const list: Theme[] = [];
    for (let i = 0; i < 300; i++) list.push(surprise({ before: list, chance }));
    const familyOf = ({ name }: Theme) => families.findIndex(({ names }) => names.includes(name.replace(/ \d+$/, '')));

    it('has a menu with a colour in about a third of the presses, and one that can be seen as such', () => {
        const coloured = list.filter((one) => one.menu);
        expect(coloured.length / list.length).toBeGreaterThan(0.28);
        expect(coloured.length / list.length).toBeLessThan(0.45);
        for (const kind of ['accent', '#']) expect(coloured.some((one) => one.menu!.startsWith(kind))).toBe(true);
        for (const theme of coloured)
            expect(apart(menuLook(theme)!.colour, theme.page), JSON.stringify(theme)).toBeGreaterThanOrEqual(0.075);
    });

    it('has pages of a clear colour among the soft ones, by day too', () => {
        for (const [base, clear] of [
            ['dark', 0.045],
            ['light', 0.027],
        ] as const) {
            const pages = list.filter((one) => one.base === base).map((one) => toOklch(one.page)[1]);
            const share = pages.filter((c) => c > clear).length / pages.length;
            expect(share, base).toBeGreaterThan(0.15);
            expect(share, base).toBeLessThan(0.6);
        }
    });

    it('has no menu in an accent that fights with a dark page', () => {
        const some = list.filter((one) => one.menu === 'accent' && one.base === 'dark' && toOklch(one.page)[1] > 0.015);
        expect(some.length).toBeGreaterThan(5);
        for (const theme of some) {
            const away = Math.abs(toOklch(theme.accent)[2] - toOklch(theme.page)[2]);
            expect(Math.min(away, 360 - away), JSON.stringify(theme)).toBeLessThan(65);
        }
    });

    it('never has a name again, nor one of the own themes, and three in a row are of three families', () => {
        expect(new Set(list.map((one) => one.name)).size).toBe(list.length);
        for (const [at] of list.entries())
            if (at > 1) expect(new Set(list.slice(at - 2, at + 1).map(familyOf)).size).toBe(3);
        const taken = families.flatMap(({ names }) => names).map((name) => name.toUpperCase());
        for (let i = 0; i < 20; i++) {
            const { name } = surprise({ taken, chance });
            expect(freeName(name, taken)).toBe(name);
        }
    });

    it('comes from every family, and can be sent to somebody as a file', () => {
        expect(new Set(list.map(familyOf)).size).toBe(families.length);
        for (const theme of list) expect(parseTheme(printTheme(theme)).theme).toEqual(theme);
    });

    it('has no accent that looks like a state, also where the first try would have had one', () => {
        // Found among 800 seeds: without the check, each of these gives a blue like that of "deploying".
        for (const start of [189, 450, 517, 537, 706, 797]) {
            let own = start;
            const next = () => (own = (own * 48271) % 2147483647) / 2147483647;
            for (let i = 0; i < 5; i++) next();
            expect(derive(surprise({ only: 'light', chance: next }), true).like, `${start}`).toBeNull();
        }
    });

    it('is for one half of the day when somebody follows the device', () => {
        for (const only of ['dark', 'light'] as const)
            for (let i = 0; i < 25; i++) expect(surprise({ only, chance }).base).toBe(only);
    });
});

describe('a run of bad luck', () => {
    // As the generator asks it: nothing had to move, and the accent does not look like a state.
    const reads = (theme: Theme) => {
        const { moved, like } = derive(theme, true);
        return !moved.length && like === null;
    };

    it('has a middle that can be read in every family', () => {
        for (const family of families) expect(reads(calmest(family)[1]), family.names[0]).toBe(true);
    });

    it('still ends with a theme that can be read, whatever was shown before', () => {
        for (const only of ['light', 'dark'] as const)
            for (const value of [0, 0.99]) {
                const before: Theme[] = [];
                for (let press = 0; press < 3; press++) {
                    const theme = surprise({ only, before, chance: () => value });
                    expect([reads(theme), theme.base], `${value} ${JSON.stringify(theme)}`).toEqual([true, only]);
                    before.push(theme);
                }
                expect(new Set(before.map(({ name }) => name)).size).toBe(3);
            }
        // Every try is used here, which takes seconds on a busy machine.
    }, 20_000);
});
