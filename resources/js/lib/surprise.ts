import {
    bearsStates,
    cardStyles,
    derive,
    menuLook,
    movedAccent,
    toHex,
    toOklch,
    type Base,
    type CardStyle,
    type Corners,
    type MenuColour,
    type Theme,
} from './theme';
import { freeName } from './themeFile';

/*
 * A theme at random that looks as if somebody had chosen it. The page comes from a family of tones, the accent is one
 * that goes well with this family, and the menu keeps to the colour of the page or of the accent. What would have to
 * move so that it can be read, or would look like the colour of a state, is not shown at all.
 */

interface Family {
    base: Base;
    /** What a theme of it can be called. */
    names: readonly string[];
    /** Hue of the page, from and to. */
    hue: readonly [number, number];
    /** How strong the page is, from and to. The bold ones among them are stronger. */
    chroma: readonly [number, number];
    /** Hues of accents that go well with it. */
    accents: readonly number[];
}

const family = (
    base: Base,
    names: string,
    hue: Family['hue'],
    chroma: Family['chroma'],
    accents: Family['accents'],
): Family => ({ base, names: names.split(', '), hue, chroma, accents });

export const families: readonly Family[] = [
    family(
        'dark',
        'Midnight, Night train, Blue hour, Ink, Orbit, Storm',
        [262, 274],
        [0.035, 0.05],
        [190, 55, 345, 225],
    ),
    family('dark', 'Lagoon, Deep sea, Reef, Fjord, Tide, Kelp', [212, 228], [0.03, 0.042], [190, 50, 350, 300]),
    family('dark', 'Pine, Fern, Moss, Cedar, Juniper, Ivy', [160, 174], [0.022, 0.034], [55, 190, 120, 340]),
    family('dark', 'Plum, Fig, Grape, Orchid, Dusk, Elderberry', [305, 322], [0.04, 0.056], [345, 190, 55, 290]),
    family('dark', 'Mulberry, Velvet, Cherry, Rosewood, Garnet, Ruby', [350, 366], [0.032, 0.045], [345, 50, 190, 300]),
    family('dark', 'Clove, Coffee, Cocoa, Walnut, Chestnut, Cinnamon', [48, 68], [0.014, 0.024], [50, 190, 120, 345]),
    family(
        'dark',
        'Basalt, Graphite, Slate, Soot, Iron, Pebble',
        [240, 280],
        [0.003, 0.01],
        [50, 190, 300, 345, 120, 225],
    ),
    family('light', 'Linen, Oat, Honey, Straw, Wheat, Vanilla', [78, 92], [0.014, 0.026], [190, 50, 280, 345]),
    family('light', 'Mist, Cloud, Frost, Ice, Breeze, Glacier', [235, 262], [0.007, 0.014], [280, 190, 345, 50]),
    family('light', 'Sage, Mint, Pistachio, Melon, Meadow, Clover', [145, 170], [0.012, 0.022], [190, 50, 300, 225]),
    family('light', 'Peony, Blossom, Rose, Shell, Petal, Peach', [350, 372], [0.01, 0.02], [345, 300, 190, 225]),
    family(
        'light',
        'Heather, Lilac, Lavender, Iris, Thistle, Wisteria',
        [295, 315],
        [0.012, 0.024],
        [300, 345, 190, 280],
    ),
];

/** From 0 to 1, as Math.random. A test gives its own, so that every run has the same themes. */
type Chance = () => number;
const between = (chance: Chance, from: number, to: number) => from + chance() * (to - from);
const one = <T>(chance: Chance, list: readonly T[]): T =>
    list[Math.min(list.length - 1, Math.floor(chance() * list.length))];
/** Some more often than others. */
const weighed = <T>(chance: Chance, list: readonly (readonly [T, number])[]): T => {
    let left = chance() * list.reduce((sum, [, weight]) => sum + weight, 0);
    return (list.find(([, weight]) => (left -= weight) < 0) ?? list[0])[0];
};
/** How far apart two hues are, up to 180. */
const turn = (a: number, b: number) => Math.abs(((((a - b) % 360) + 540) % 360) - 180);

/** What is decided before a colour is tried, so that colours that cannot be read do not make one kind rare. */
interface Plan {
    family: Family;
    /** A page of a clear colour, and not only a touch of it. */
    bold: boolean;
    menu: 'quiet' | 'accent' | 'own';
}

const plan = (chance: Chance, from: readonly Family[]): Plan => ({
    family: one(chance, from),
    bold: chance() < 0.4,
    menu: weighed(chance, [
        ['quiet', 13],
        ['accent', 3],
        ['own', 4],
    ]),
});

/** How light a page is, and how strong a bold one is. Outside of this the words of the states could not be read. */
const room: Record<Base, Record<'soft' | 'bold' | 'chroma', readonly [number, number]>> = {
    dark: { soft: [0.145, 0.19], bold: [0.165, 0.195], chroma: [0.052, 0.068] },
    light: { soft: [0.925, 0.955], bold: [0.932, 0.942], chroma: [0.034, 0.044] },
};

function make(chance: Chance, { family: { base, names, ...family }, bold, menu }: Plan): Theme {
    const dark = base === 'dark';
    // The greys stay grey.
    const strong = bold && family.chroma[1] > 0.012;
    const hue = between(chance, ...family.hue) % 360;
    const chroma = between(chance, ...(strong ? room[base].chroma : family.chroma));
    const L = between(chance, ...(strong ? room[base].bold : room[base].soft));
    // In the dark, a menu in a shade of the accent beside a page of quite another colour looks like two themes.
    const suits = family.accents.filter(
        (accent) => menu !== 'accent' || !dark || chroma < 0.012 || turn(accent, hue) < 50,
    );
    const accent = one(chance, suits.length ? suits : family.accents) + between(chance, -6, 6);
    const corners = weighed<Corners | 'normal'>(chance, [
        ['normal', 5],
        ['round', 3],
        ['sharp', 2],
    ]);
    // By day a deep menu. In the dark one of a clear colour, lighter than the page or darker, whatever has the room.
    const own = !dark
        ? [between(chance, 0.225, 0.25), between(chance, 0.045, 0.066), hue]
        : [L < 0.168 ? 0.245 : 0.115, 0.066, hue];
    return {
        name: names[0],
        base,
        page: toHex([L, chroma, hue]),
        card: dark
            ? toHex([L + between(chance, 0.045, 0.06), chroma, hue])
            : toHex([0.99, Math.min(chroma, 0.006), hue]),
        accent: toHex(dark ? [between(chance, 0.76, 0.81), 0.13, accent] : [between(chance, 0.42, 0.47), 0.14, accent]),
        cards: weighed<CardStyle>(chance, [
            [cardStyles[2], 5],
            [cardStyles[1], 3],
            [cardStyles[0], 2],
        ]),
        ...(corners !== 'normal' && { corners }),
        ...(menu !== 'quiet' && {
            menu: menu === 'accent' ? menu : (toHex(own as [number, number, number]) as MenuColour),
        }),
    };
}

/** How far apart two colours look. */
export const apart = (a: string, b: string) => {
    const [[l, c, h], [m, d, i]] = [toOklch(a), toOklch(b)];
    const [x, y] = [(h * Math.PI) / 180, (i * Math.PI) / 180];
    return Math.hypot(l - m, c * Math.cos(x) - d * Math.cos(y), c * Math.sin(x) - d * Math.sin(y));
};
/** Whether somebody would call them the same: a page and an accent that hardly differ. */
export const alike = (a: Theme, b: Theme) =>
    a.base === b.base && apart(a.page, b.page) < 0.045 && apart(a.accent, b.accent) < 0.1;

/** Nothing of it had to move, its accent does not look like a state, and a menu with a colour can be seen as one. */
function good(theme: Theme): boolean {
    // The rest is much more work, and most of what cannot be read is known by now.
    if (!bearsStates(theme.base, theme.page) || !bearsStates(theme.base, theme.card)) return false;
    const menu = menuLook(theme);
    if (menu && (menu.moved || apart(menu.colour, theme.page) < 0.075)) return false;
    const { moved, like } = derive(theme, true);
    return !moved.length && like === null && !movedAccent(theme, true).length;
}

/** The middle of a family, which can always be read. For when chance finds nothing. */
export function calmest(family: Family): [Plan, Theme] {
    const what: Plan = { family, bold: false, menu: 'quiet' };
    return [what, make(() => 0.5, what)];
}

/** The family of a name, also when the name has a number. */
const familyOf = (name: string) => families.find(({ names }) => names.includes(name.replace(/ \d+$/, '')));

/**
 * `before` are the ones that were shown already, the newest at the end: a name of them does not come again, and three
 * in a row are of three families. `taken` are the names of the own themes. `only` is for whoever follows the device.
 */
export function surprise({
    before = [],
    taken = [],
    only,
    chance = Math.random,
}: { before?: readonly Theme[]; taken?: readonly string[]; only?: Base; chance?: Chance } = {}): Theme {
    const last = before.slice(-3);
    const seen = last.map((theme) => familyOf(theme.name));
    const from = families.filter((family) => (!only || family.base === only) && !seen.includes(family));
    const fits = (theme: Theme) => good(theme) && !last.some((was) => alike(theme, was));
    let what = plan(chance, from);
    let theme = make(chance, what);
    for (let tries = 1; tries < 120 && !fits(theme); tries++) {
        // Some plans have hardly any room. Then it is another family, and the menu stays as it was meant.
        if (tries % 12 === 0) what = { ...plan(chance, from), menu: what.menu };
        theme = make(chance, what);
    }
    if (!fits(theme)) {
        const calm = from.map(calmest);
        [what, theme] = calm.find(([, one]) => fits(one)) ?? calm[0];
    }
    const used = [...taken, ...before.map(({ name }) => name)];
    const { names } = what.family;
    const free = names.filter((name) => !used.some((other) => other.toLowerCase() === name.toLowerCase()));
    return { ...theme, name: free.length ? one(chance, free) : freeName(one(chance, names), used) };
}
