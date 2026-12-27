/*
 * Themes: everything the panel paints is worked out here from three colours, the page, the card and the
 * accent. Nothing in this file touches the browser; hooks/useTheme.ts keeps and applies the result.
 *
 * The maths is in OKLCH, where one step of lightness looks the same in every colour. Contrast is WCAG 2:
 * text keeps 4.5:1 and marks 3:1 on every surface they stand on. A colour that cannot do that moves to the
 * nearest one that can, and `moved` says so. The colours of a state are never worked out, only respected.
 */

export type Base = 'dark' | 'light';
export type CardStyle = 'flat' | 'outlined' | 'raised';

export interface Theme {
    name: string;
    base: Base;
    page: string;
    card: string;
    accent: string;
    cards: CardStyle;
    /** Not there: normal. */
    corners?: Corners;
    /** The colour of the side menu. Not there: quiet, close to the page. */
    menu?: MenuColour;
}

type Colours = Omit<Theme, 'name'>;
export type ReadyId = 'dark' | 'raised' | 'harbour' | 'light' | 'paper';

/** Sokmo's own teal. In a ready theme the main button stays neutral with it (decision 0024). */
export const BRAND = '#2bccb4';

export const readyThemes: (Theme & { id: ReadyId })[] = [
    { id: 'raised', name: 'Raised', base: 'dark', page: '#07090c', card: '#151a21', accent: BRAND, cards: 'raised' },
    { id: 'dark', name: 'Dark', base: 'dark', page: '#07080a', card: '#0e1014', accent: BRAND, cards: 'outlined' },
    {
        id: 'harbour',
        name: 'Harbour',
        base: 'dark',
        page: '#0a1424',
        card: '#132136',
        accent: BRAND,
        cards: 'outlined',
    },
    { id: 'light', name: 'Light', base: 'light', page: '#e8ebef', card: '#ffffff', accent: BRAND, cards: 'raised' },
    { id: 'paper', name: 'Paper', base: 'light', page: '#efe8d9', card: '#fffdf8', accent: BRAND, cards: 'outlined' },
];

export const readyTheme = (id: ReadyId) => readyThemes.find((theme) => theme.id === id)!;

/** What shows for whoever never chose. */
export const defaults: Record<Base, ReadyId> = { dark: 'raised', light: 'light' };

/** Before there were themes, dark had two more tones. Whoever had one finds it as their own theme. */
export const oldTones: Theme[] = [
    { name: 'Dimmed', base: 'dark', page: '#12171f', card: '#1b2029', accent: BRAND, cards: 'outlined' },
    { name: 'Black', base: 'dark', page: '#000000', card: '#0b0b0d', accent: BRAND, cards: 'outlined' },
];

const surfaces = ['base', 'page', 'card', 'cards'] as const;
const sameSurfaces = (a: Colours, b: Colours) => surfaces.every((part) => a[part] === b[part]);
/** The accent colours the main button, but not with Sokmo's own teal in a ready theme or in an old tone. */
const isNeutral = (theme: Colours, own: boolean) =>
    theme.accent.toLowerCase() === BRAND && (!own || oldTones.some((tone) => sameSurfaces(tone, theme)));

/** Hues that no state uses: green is up, amber is slow, red is down and blue is deploying. */
export const readyAccents: { name: string; colour: string }[] = [
    { name: 'Sokmo', colour: BRAND },
    { name: 'Indigo', colour: '#7c7ff2' },
    { name: 'Violet', colour: '#ab76f0' },
    { name: 'Pink', colour: '#e562ab' },
    { name: 'Orange', colour: '#f07f3c' },
    { name: 'Graphite', colour: '#8b93a3' },
];

export const cardStyles: CardStyle[] = ['flat', 'outlined', 'raised'];
/** What is not there is normal, so a theme from before there were corners is still whole. */
export type Corners = 'sharp' | 'round';
export const asCorners = (value: unknown): Corners | undefined =>
    value === 'sharp' || value === 'round' ? value : undefined;

/** A deep shade of the accent, or a colour of one's own. */
export type MenuColour = 'accent' | `#${string}`;
export const asMenu = (value: unknown): MenuColour | undefined =>
    value === 'accent' || isHex(value) ? (value as MenuColour) : undefined;

// ------------------------------------------------------------ colour maths

/** Lightness 0 to 1, chroma from 0, hue in degrees. */
export type Oklch = [number, number, number];
type Rgb = [number, number, number];

const HEX = /^#[0-9a-f]{6}$/i;
export const isHex = (value: unknown): value is string => typeof value === 'string' && HEX.test(value);

const toRgb = (hex: string): Rgb => [1, 3, 5].map((at) => parseInt(hex.slice(at, at + 2), 16) / 255) as Rgb;
const linear = (v: number) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
const gamma = (v: number) => (v <= 0.0031308 ? v * 12.92 : 1.055 * v ** (1 / 2.4) - 0.055);
const clamp = (v: number, low: number, high: number) => Math.min(high, Math.max(low, v));

function luminance(hex: string): number {
    const [r, g, b] = toRgb(hex).map(linear);
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

export function contrast(a: string, b: string): number {
    const [x, y] = [luminance(a), luminance(b)];
    return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
}

export function toOklch(hex: string): Oklch {
    const [r, g, b] = toRgb(hex).map(linear);
    const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
    const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
    const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
    const a = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
    const c = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
    return [
        0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
        Math.hypot(a, c),
        ((Math.atan2(c, a) * 180) / Math.PI + 360) % 360,
    ];
}

function toLinear([L, C, H]: Oklch): Rgb {
    const a = C * Math.cos((H * Math.PI) / 180);
    const b = C * Math.sin((H * Math.PI) / 180);
    const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
    const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
    const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
    return [
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
    ];
}

/** A colour that a screen cannot show loses chroma, never its hue or lightness. */
export function toHex([L, C, H]: Oklch): string {
    const l = clamp(L, 0, 1);
    const shows = (c: number) => toLinear([l, c, H]).every((v) => v > -0.0005 && v < 1.0005);
    let chroma = Math.max(0, C);
    if (!shows(chroma)) {
        let [low, high] = [0, chroma];
        for (let i = 0; i < 18; i++) {
            const middle = (low + high) / 2;
            if (shows(middle)) low = middle;
            else high = middle;
        }
        chroma = low;
    }
    const parts = toLinear([l, chroma, H]).map((v) => Math.round(gamma(clamp(v, 0, 1)) * 255));
    return `#${parts.map((v) => v.toString(16).padStart(2, '0')).join('')}`;
}

/** What is seen when a see-through colour lies on another one. */
export function over(top: string, alpha: number, under: string): string {
    const [a, b] = [toRgb(top), toRgb(under)];
    const parts = a.map((v, i) => Math.round((v * alpha + b[i] * (1 - alpha)) * 255));
    return `#${parts.map((v) => v.toString(16).padStart(2, '0')).join('')}`;
}

const lighter = (hex: string, by: number) => {
    const [L, C, H] = toOklch(hex);
    return toHex([L + by, C, H]);
};

const STEP = 0.004;

/**
 * The colour itself when it is good, else the one nearest in lightness that is. `way` allows one direction
 * only. Null when no lightness will do.
 */
export function nearest(hex: string, good: (hex: string) => boolean, way: -1 | 0 | 1 = 0): string | null {
    return good(hex) ? hex : from(toOklch(hex), good, way);
}

function from([L, C, H]: Oklch, good: (hex: string) => boolean, way: -1 | 0 | 1): string | null {
    for (let step = 0; step <= 1 + STEP; step += STEP)
        for (const side of way ? [way] : [1, -1]) {
            const at = L + side * step;
            if (at < -STEP || at > 1 + STEP) continue;
            const tried = toHex([at, C, H]);
            if (good(tried)) return tried;
        }
    return null;
}

// ------------------------------------------------------------ states: read, never written

/** As in app.css; a test holds both to the same values. The tint lies behind the words. In the
    light it is solid, so that a notice on the page is as clear as one on a card. */
export const states: Record<
    Base,
    { text: Record<string, [text: string, tint: string, alpha: number]>; marks: string[] }
> = {
    dark: {
        text: {
            success: ['#45cc8a', '#45cc8a', 0.12],
            attention: ['#e3b055', '#e3b055', 0.12],
            danger: ['#f2646a', '#f2646a', 0.12],
            info: ['#7cb0ff', '#7cb0ff', 0.12],
        },
        marks: ['#36a980', '#e3b055', '#ff5f64', '#5f93f0'],
    },
    light: {
        text: {
            success: ['#0f6a38', '#e3f3ea', 1],
            attention: ['#794e00', '#faeed3', 1],
            danger: ['#ab2530', '#fce8e8', 1],
            info: ['#2857b0', '#e5edfb', 1],
        },
        marks: ['#2f9467', '#b07b12', '#b3202c', '#3e74d0'],
    },
};

export const TEXT = 4.5;
export const MARK = 3;

/** Whether every state can be read on this surface, also on its own tint. */
export function bearsStates(base: Base, surface: string): boolean {
    const { text, marks } = states[base];
    return (
        Object.values(text).every(
            ([words, tint, alpha]) =>
                contrast(words, surface) >= TEXT && contrast(words, over(tint, alpha, surface)) >= TEXT,
        ) && marks.every((mark) => contrast(mark, surface) >= MARK)
    );
}

// ------------------------------------------------------------ surfaces

/** More colour than this, and a page fights with the colours of the states. The dark bears more of it. */
const MOST_CHROMA: Record<Base, number> = { dark: 0.07, light: 0.045 };

/** How much a card differs from the page by its fill alone. Without a line or a shadow it needs more. */
const APART: Record<CardStyle, number> = { flat: 1.2, outlined: 1.05, raised: 1.09 };

export interface Move {
    part: 'page' | 'card';
    from: string;
    to: string;
    /** What it is now, seen from the colour that was chosen. */
    now: 'darker' | 'lighter' | 'calmer';
    /** What asked for it first: words that could not be read, too much colour, or a card that did not stand out. */
    why: 'read' | 'calm' | 'apart';
}

export interface Look {
    base: Base;
    cards: CardStyle;
    /** The tokens of app.css that differ from its own dark or light look: names to plain colours. */
    set: Record<string, string>;
    moved: Move[];
    /** The main button does not have the accent. */
    neutral: boolean;
    /** The state whose colour the accent looks like. */
    like: string | null;
    /** The weakest text and the weakest mark, for the page that shows them. */
    text: number;
    mark: number;
}

const calm = (base: Base, hex: string) => {
    const [L, C, H] = toOklch(hex);
    return C > MOST_CHROMA[base] ? toHex([L, MOST_CHROMA[base], H]) : hex.toLowerCase();
};

/** Too much colour is made calmer. Everything else only gets darker or lighter, also when it is by very little. */
const wayOf = (was: string, to: string, why: Move['why']): Move['now'] =>
    why === 'calm' ? 'calmer' : toOklch(to)[0] < toOklch(was)[0] ? 'darker' : 'lighter';

/** The nearest page and card on which everything can be read and a card stands out. */
export function settle(theme: Pick<Theme, 'base' | 'page' | 'card' | 'cards'>): {
    page: string;
    card: string;
    moved: Move[];
} {
    const { base, cards } = theme;
    // A raised card is a little lighter at its top.
    const bears = (hex: string) =>
        bearsStates(base, hex) && (cards !== 'raised' || bearsStates(base, topOf(base, hex)));
    const floor = base === 'dark' ? '#000000' : '#ffffff';
    const calmed = { page: calm(base, theme.page), card: calm(base, theme.card) };
    let page = nearest(calmed.page, bears) ?? floor;
    let card = nearest(calmed.card, bears) ?? floor;
    const read = { page, card };
    // A card is lighter than its page, in the dark and by day: the page gives way first.
    const apart = (a: string, b: string) => contrast(a, b) >= APART[cards] && luminance(b) > luminance(a);
    if (!apart(page, card)) {
        const darker = nearest(page, (hex) => bears(hex) && apart(hex, card), -1);
        if (darker) page = darker;
        else {
            // No room below the card: the page goes as low as it has to, and the card comes up to it.
            page = base === 'dark' ? floor : (nearest(page, (hex) => bears(hex) && apart(hex, floor), -1) ?? floor);
            card = nearest(card, (hex) => bears(hex) && apart(page, hex), 1) ?? card;
        }
    }
    const moved = (['page', 'card'] as const).flatMap((part): Move[] => {
        const [was, to] = [theme[part].toLowerCase(), part === 'page' ? page : card];
        if (to === was) return [];
        const why = read[part] !== calmed[part] ? 'read' : to !== read[part] ? 'apart' : 'calm';
        return [{ part, from: was, to, now: wayOf(was, to, why), why }];
    });
    return { page, card, moved };
}

const topOf = (base: Base, card: string) => (base === 'dark' ? lighter(card, 0.014) : card);

/** Dialogs and menus lie higher than a card, unless a state could no longer be read there. */
function dialogOf(base: Base, card: string): string {
    const higher = lighter(card, base === 'dark' ? 0.018 : 0.01);
    return bearsStates(base, higher) ? higher : card;
}

/** A field, a row or a card on a card: a step away from it, as far as every state can still be read there. */
function partOf(base: Base, card: string, step: string): string {
    return nearest(step, (hex) => bearsStates(base, hex), base === 'dark' ? -1 : 1) ?? card;
}

/** Which colour the greys lean to: the card's, or the page's when the card is plain white or grey. */
const lean = (page: string, card: string) => (toOklch(card)[1] < 0.004 ? page : card);

/** A grey with a breath of the card's colour, at least this far from every surface it stands on. */
function ink(base: Base, tint: string, lightness: number, need: number, grounds: string[]): string {
    const [, C, H] = toOklch(tint);
    const good = (hex: string) => grounds.every((ground) => contrast(hex, ground) >= need);
    const way = base === 'dark' ? 1 : -1;
    return from([lightness, Math.min(0.014, C + 0.006), H], good, way) ?? (base === 'dark' ? '#ffffff' : '#000000');
}

/** A line: the first step away from the ground that reaches this contrast with it. */
function line(base: Base, ground: string, ratio: number, tint = ground): string {
    const [L] = toOklch(ground);
    const [, C, H] = toOklch(tint);
    const start: Oklch = [L, Math.min(0.03, C + 0.004), H];
    return from(start, (hex) => contrast(hex, ground) >= ratio, base === 'dark' ? 1 : -1) ?? ground;
}

const see = (hex: string, alpha: number) => {
    const [r, g, b] = toRgb(hex).map((v) => Math.round(v * 255));
    return `rgb(${r} ${g} ${b} / ${alpha})`;
};

/** What stands in app.css for each base: its own accent and its neutral main button. */
const home = {
    dark: { mark: BRAND, link: '#5addc7', button: ['#e6e9ef', '#ffffff', '#cfd4dd', '#0b0d10'] },
    light: { mark: '#028779', link: '#006e61', button: ['#12151a', '#2a2f38', '#000000', '#ffffff'] },
} as const;
const INK = '#0b0d10';

/** `own`: somebody made it, so its accent colours the main button too. */
export function derive(theme: Colours, own = false): Look {
    const { base, cards } = theme;
    const dark = base === 'dark';
    const { page, card, moved } = settle(theme);
    const raised = cards === 'raised';

    // Fields and the side menu lie lower than a card; buttons, chips and dialogs lie higher.
    const [pageL, cardL] = [toOklch(page)[0], toOklch(card)[0]];
    const between = (part: number) => lighter(page, (cardL - pageL) * part);
    const tint = lean(page, card);
    const [, C, H] = toOklch(tint);
    const below = (by: number) => toHex([cardL - by, Math.min(C, 0.012), H]);
    const sunken = dark ? (raised ? page : between(0.3)) : below(0.045);
    const subtle = partOf(base, card, dark ? lighter(card, 0.02) : below(0.02));
    const chip = dark ? lighter(card, 0.045) : below(0.058);
    const dialog = dialogOf(base, card);
    const field = dark ? (raised ? page : subtle) : card;
    const menu = dark ? (raised ? between(0.25) : sunken) : lighter(page, 0.018);
    const head = dark ? lighter(card, raised ? -0.022 : 0.012) : below(0.027);
    const top = raised ? topOf(base, card) : card;
    const bottom = raised && dark ? lighter(card, -0.014) : card;

    const grounds = [page, sunken, menu, card, subtle, chip, dialog, field, head, top, bottom];
    const strong = ink(base, tint, dark ? 0.9 : 0.2, 7, grounds);
    const second = ink(base, tint, dark ? 0.76 : 0.37, 5.5, grounds);
    const quiet = ink(base, tint, dark ? 0.61 : 0.52, TEXT, grounds);

    const none = line(base, top, MARK, tint);
    // Fields stand on cards and in dialogs: the one that is closest to the edge counts.
    const frame = line(base, dark && luminance(top) < luminance(dialog) ? dialog : top, MARK, tint);
    const edge = line(base, card, dark ? 1.35 : 1.3, tint);

    // The accent: as words, as a mark, and as the main button.
    const brand = theme.accent.toLowerCase() === BRAND;
    const towards = dark ? 1 : -1;
    const [link, mark] = [
        [brand ? home[base].link : theme.accent, TEXT],
        [brand ? home[base].mark : theme.accent, MARK],
    ].map(([start, need]) => {
        // A chosen card has its colour once, and a badge on it twice.
        const twice = (hex: string) =>
            [page, card, top, menu, dialog].flatMap((ground) => {
                const chosen = over(hex, tintOf[base], ground);
                return [chosen, over(hex, tintOf[base], chosen)];
            });
        const good = (hex: string) =>
            [...grounds, ...twice(hex)].every((ground) => contrast(hex, ground) >= Number(need));
        return nearest(String(start), good) ?? nearest(String(start), good, towards) ?? strong;
    });
    // Muted text also stands on a chosen card or row and on the colour of a state. Quiet text becomes muted there
    // (app.css).
    const coloured = [page, card, top, menu, dialog].flatMap((ground) => [
        over(mark, tintOf[base], ground),
        over(strong, chosenOf[base], ground),
        ...Object.values(states[base].text).map(([, behind, alpha]) => over(behind, alpha, ground)),
    ]);
    const plain = ink(base, tint, dark ? 0.68 : 0.47, 5, grounds);
    const muted = ink(base, tint, toOklch(plain)[0], TEXT, coloured);
    const neutral = isNeutral(theme, own);
    const button = neutral ? home[base].button : buttonOf(base, theme.accent, dark ? [card, dialog] : [card, page]);

    const set: Record<string, string> = {
        canvas: page,
        sunken,
        menu,
        panel: card,
        head,
        subtle,
        raised: chip,
        inset: sunken,
        overlay: dialog,
        control: field,
        'control-hover': chip,
        hover: see(strong, dark ? 0.05 : 0.045),
        selected: see(strong, chosenOf[base]),
        fg: strong,
        'fg-2': second,
        'fg-muted': muted,
        'fg-subtle': quiet,
        line: edge,
        'line-muted': line(base, card, dark ? 1.24 : 1.18, tint),
        'line-strong': line(base, card, dark ? 2 : 2.1, tint),
        'control-line': frame,
        'card-line': cardLine(base, cards, page, card),
        'card-light': dark ? line(base, top, 1.55) : cardLine(base, cards, page, card),
        'card-top': top,
        'card-bottom': bottom,
        'cell-none': none,
        'cell-neutral': line(base, card, 3.4, tint),
        'cell-quiet': quietMark(base, top),
        'code-muted': quiet,
        'brand-mark': mark,
        accent: button[0],
        'accent-hover': button[1],
        'accent-active': button[2],
        'on-accent': button[3],
        'accent-fg': link,
        'accent-muted': see(mark, tintOf[base]),
        'accent-line': see(mark, 0.42),
        ring: mark,
    };
    const words = [strong, second, muted, quiet, link];
    return {
        base,
        cards,
        set: Object.fromEntries(Object.entries(set).map(([name, value]) => [`--s-${name}`, value])),
        moved,
        neutral,
        like: likeState(theme.accent, base),
        text: Math.min(
            ...words.flatMap((word) => grounds.map((ground) => contrast(word, ground))),
            ...Object.values(states[base].text).flatMap(([word, behind, alpha]) =>
                [page, card, top, subtle, dialog].flatMap((ground) => [
                    contrast(word, ground),
                    contrast(word, over(behind, alpha, ground)),
                ]),
            ),
            contrast(button[0], button[3]),
        ),
        mark: Math.min(...[none, mark, button[0]].map((one) => contrast(one, card))),
    };
}

/**
 * Where the accent is another colour than the one that was chosen. Any difference counts: a colour only moves when it
 * could not be read or seen, so there is none from rounding. Sokmo's own teal has its shades from the start.
 */
export function movedAccent(theme: Theme, own = false): { parts: string[]; colour: string }[] {
    const { set, neutral } = derive(theme, own);
    const [words, marks, button] = ['accent-fg', 'brand-mark', 'accent'].map((name) => set[`--s-${name}`]);
    const by = new Map<string, string[]>();
    for (const [part, colour, counts] of [
        ['words', words, true],
        ['marks', marks, true],
        ['the main button', button, !neutral],
    ] as const)
        if (counts && colour !== theme.accent.toLowerCase()) by.set(colour, [...(by.get(colour) ?? []), part]);
    return Array.from(by, ([colour, parts]) => ({ colour, parts }));
}

/** How light and how strong the menu is in a shade of the accent. The same by day: a deep menu beside a light page. */
const DEEP = [0.29, 0.062] as const;

/**
 * The colours of the side menu, or null when it is quiet. The menu is a small theme of its own whose page is its
 * colour. So its words, marks and states keep the same contrast there as everywhere, and it can be dark beside a
 * light page.
 */
export function menuLook(
    theme: Theme,
): { base: Base; set: Record<string, string>; colour: string; moved: Omit<Move, 'part'> | null } | null {
    if (!theme.menu) return null;
    const [, C, H] = toOklch(theme.accent);
    const wanted = theme.menu === 'accent' ? toHex([DEEP[0], Math.min(DEEP[1], C), H]) : theme.menu;
    const base = baseOf(wanted);
    // Only words that could not be read, or too much colour, move it: a menu has no cards that have to stand out.
    const calmed = calm(base, wanted);
    const colour = nearest(calmed, (hex) => bearsStates(base, hex)) ?? (base === 'dark' ? '#000000' : '#ffffff');
    // The rest of the small theme gives way: a page below it, or a card above it where there is no room below.
    const small = { base, accent: theme.accent, cards: 'outlined' as const };
    const below = { ...small, page: lighter(colour, -0.035), card: colour };
    const above = { ...small, page: colour, card: lighter(colour, base === 'dark' ? 0.045 : 0.03) };
    const { set } = derive(settle(below).card === colour ? below : above);
    const why = colour === calmed ? 'calm' : 'read';
    const moved =
        theme.menu === 'accent' || colour === wanted.toLowerCase()
            ? null
            : ({
                  from: wanted,
                  to: colour,
                  now: wayOf(wanted, colour, why),
                  why,
              } as const);
    return { base, colour, set: { ...set, '--s-menu': colour }, moved };
}

const tintOf: Record<Base, number> = { dark: 0.12, light: 0.1 };
/** The grey of a chosen row, such as a search result. */
const chosenOf: Record<Base, number> = { dark: 0.09, light: 0.08 };

/** What <html> gets: the style of its cards, and the variables that are not as in app.css. */
export interface Paint {
    cards: CardStyle;
    corners?: Corners;
    /** Today's Dark has its own colours in app.css, a little softer than they are worked out here. */
    tone?: 'dark';
    set: Record<string, string>;
}

/** What depends on the accent. Muted text does, because it stands on the accent's tint. */
const ACCENT = /^--s-(?:brand-mark|on-accent|accent.*|ring|fg-muted)$/;

/** Null for the two defaults: app.css has them, and Dark too. With another accent only that is set. */
export function paintOf(theme: Theme, own = false): Paint | null {
    const paint = coloursOf(theme, own);
    const { cards, corners } = theme;
    return corners ? { ...(paint ?? { cards, set: {} }), corners } : paint;
}

function coloursOf(theme: Theme, own: boolean): Paint | null {
    const { set, neutral } = derive(theme, own);
    const id = [...Object.values(defaults), 'dark' as const].find((one) => sameSurfaces(readyTheme(one), theme));
    if (!id) return { cards: theme.cards, set };
    const accent = Object.fromEntries(Object.entries(set).filter(([name]) => ACCENT.test(name)));
    if (id === 'dark') return { cards: theme.cards, tone: 'dark', set: neutral ? {} : accent };
    return neutral ? null : { cards: theme.cards, set: accent };
}

function cardLine(base: Base, cards: CardStyle, page: string, card: string): string {
    if (cards === 'flat') return card;
    if (base === 'light') return line(base, page, cards === 'raised' ? 1.16 : 1.36);
    const [L, C, H] = toOklch(card);
    const start: Oklch = [L, Math.min(0.03, C + 0.004), H];
    const need = cards === 'raised' ? 1.5 : 1.75;
    return from(start, (hex) => contrast(hex, page) >= need && contrast(hex, card) >= 1.3, 1) ?? card;
}

/** "Up" in a grid of hundreds: the hue of up, only as strong as a mark has to be. */
const quietMark = (base: Base, ground: string) =>
    nearest(base === 'dark' ? '#1c5a41' : '#8fd3b2', (hex) => contrast(hex, ground) >= MARK, base === 'dark' ? 1 : -1)!;

/** Fill, hover, pressed, and the words on it. All three carry the same words. */
function buttonOf(base: Base, accent: string, grounds: string[]): [string, string, string, string] {
    // White words first when the accent hardly has to change for them, then dark ones, then white at any rate.
    const ways = [
        ['#ffffff', 0.1],
        [INK, 1],
        ['#ffffff', 1],
    ] as const;
    for (const [words, most] of ways) {
        const [hover, pressed] = words === INK ? [0.035, -0.035] : [-0.035, -0.06];
        const shades = (fill: string) => [fill, lighter(fill, hover), lighter(fill, pressed)] as const;
        const good = (hex: string) =>
            grounds.every((ground) => contrast(hex, ground) >= MARK) &&
            shades(hex).every((shade) => contrast(shade, words) >= TEXT);
        const fill = nearest(accent, good);
        if (fill && Math.abs(toOklch(fill)[0] - toOklch(accent)[0]) < most) return [...shades(fill), words];
    }
    return [...home[base].button];
}

const named: Record<string, string> = { success: 'up', attention: 'slow', danger: 'down', info: 'deploying' };

function likeState(accent: string, base: Base): string | null {
    const [, C, H] = toOklch(accent);
    if (C < 0.06) return null;
    const away = (hex: string) => {
        const turn = Math.abs(H - toOklch(hex)[2]);
        return Math.min(turn, 360 - turn);
    };
    const [state, [colour]] = Object.entries(states[base].text).sort((a, b) => away(a[1][0]) - away(b[1][0]))[0];
    return away(colour) < 13 ? named[state] : null;
}

// ------------------------------------------------------------ a theme as text

const NAME = /^[\p{L}\p{N}][\p{L}\p{M}\p{N} ._'’&()+-]{0,39}$/u;
export const isThemeName = (value: unknown): value is string => typeof value === 'string' && NAME.test(value);

/** Dark or light, from the page alone. */
export const baseOf = (page: string): Base => (toOklch(page)[0] < 0.6 ? 'dark' : 'light');

export function printTheme({ name, base, page, card, accent, cards, corners, menu }: Theme): string {
    return [
        `name = "${name}"`,
        `base = "${base}"`,
        ...(corners ? [`corners = "${corners}"`] : []),
        ...(menu ? [`menu = "${menu}"`] : []),
        '',
        '[colors]',
        `background = "${page}"`,
        `card = "${card}"`,
        `accent = "${accent}"`,
        '',
        '[cards]',
        `style = "${cards}"`,
        '',
    ].join('\n');
}

export interface Problem {
    line: number | null;
    message: string;
}

const LONGEST = 4000;
const places: Record<string, readonly string[]> = {
    '': ['name', 'base', 'corners', 'menu'],
    colors: ['background', 'card', 'accent'],
    cards: ['style'],
};
const shown = (text: string) => (text.length > 24 ? `${text.slice(0, 24)}…` : text);

/**
 * Reads what somebody else wrote: a small part of TOML, only the names above and plain colours. Nothing of
 * it is ever used as CSS or as an address. `skipped` are names that this version does not know: they change
 * nothing, so that a file from a later version still opens.
 */
export function parseTheme(text: string): { theme: Theme | null; problems: Problem[]; skipped: Problem[] } {
    const problems: Problem[] = [];
    const skipped: Problem[] = [];
    const found = new Map<string, string>();
    if (text.length > LONGEST) {
        return { theme: null, problems: [{ line: null, message: 'This is too long for a theme.' }], skipped };
    }
    let place: string | null = '';
    for (const [index, raw] of text.split(/\r\n|\r|\n/).entries()) {
        const line = index + 1;
        const row = raw.trim();
        if (row === '' || row.startsWith('#')) continue;
        const section = /^\[([^[\]]*)\]\s*(?:#.*)?$/.exec(row);
        if (section) {
            const title = section[1].trim();
            place = title !== '' && Object.hasOwn(places, title) ? title : null;
            if (place === null) skipped.push({ line, message: `Sokmo does not know [${shown(title)}].` });
            continue;
        }
        if (place === null) continue;
        const key = /^([A-Za-z0-9_-]+)\s*=/.exec(row)?.[1];
        if (key && !places[place].includes(key)) {
            skipped.push({ line, message: `Sokmo does not know “${shown(key)}”.` });
            continue;
        }
        const pair = /^[^=]+=\s*(?:"([^"\\]*)"|'([^']*)')\s*(?:#.*)?$/.exec(row);
        if (!key || !pair) {
            problems.push({ line, message: `“${shown(row)}” is not a name with a value in quotes.` });
            continue;
        }
        const value = pair[1] ?? pair[2];
        if (found.has(key)) {
            problems.push({ line, message: `“${key}” is there twice.` });
            continue;
        }
        found.set(key, value);
        if (place === 'colors' && !isHex(value))
            problems.push({ line, message: `“${shown(value)}” is not a colour. Write ${key} like #1a2b3c.` });
        if (key === 'name' && !isThemeName(value))
            problems.push({ line, message: 'The name can have 40 letters, numbers and spaces.' });
        if (key === 'base' && value !== 'dark' && value !== 'light')
            problems.push({ line, message: `“${shown(value)}” is not a base. Write dark or light.` });
        if (key === 'corners' && value !== 'normal' && !asCorners(value))
            problems.push({
                line,
                message: `“${shown(value)}” is not a kind of corner. Write sharp, normal or round.`,
            });
        if (key === 'menu' && value !== 'quiet' && !asMenu(value))
            problems.push({
                line,
                message: `“${shown(value)}” is not a colour for the menu. Write quiet, accent or a colour like #1a2b3c.`,
            });
        if (key === 'style' && !cardStyles.includes(value as CardStyle))
            problems.push({ line, message: `“${shown(value)}” is not a card style. Write flat, outlined or raised.` });
    }
    for (const key of places.colors)
        if (!found.has(key)) problems.push({ line: null, message: `The colour “${key}” is missing.` });
    if (problems.length > 0) return { theme: null, problems, skipped };
    const page = found.get('background')!.toLowerCase();
    const [corners, menu] = [asCorners(found.get('corners')), asMenu(found.get('menu')?.toLowerCase())];
    return {
        theme: {
            name: found.get('name') ?? 'My theme',
            base: (found.get('base') as Base | undefined) ?? baseOf(page),
            page,
            card: found.get('card')!.toLowerCase(),
            accent: found.get('accent')!.toLowerCase(),
            cards: (found.get('style') as CardStyle | undefined) ?? 'outlined',
            ...(corners && { corners }),
            ...(menu && { menu }),
        },
        problems,
        skipped,
    };
}

/** What was kept in the browser, or null when it is no theme (an older version, another program). */
export function asTheme(value: unknown): Theme | null {
    if (typeof value !== 'object' || value === null) return null;
    const { name, base, page, card, accent, cards, corners, menu } = value as Record<string, unknown>;
    if (!isThemeName(name) || !isHex(page) || !isHex(card) || !isHex(accent)) return null;
    if ((base !== 'dark' && base !== 'light') || !cardStyles.includes(cards as CardStyle)) return null;
    const [kind, colour] = [asCorners(corners), asMenu(menu)];
    return {
        name,
        base,
        page,
        card,
        accent,
        cards: cards as CardStyle,
        ...(kind && { corners: kind }),
        ...(colour && { menu: colour }),
    };
}

/** One of the list of somebody's own themes. */
export interface OwnTheme extends Theme {
    key: string;
}

/** What somebody did with one theme of the list. No theme: it is removed. */
export interface ThemeChange {
    key: string;
    theme: Theme | null;
    /** Only when the list has none with this key: for one from an older record, which may be behind. */
    add?: true;
}

export function asOwnTheme(value: unknown): OwnTheme | null {
    const theme = asTheme(value);
    const { key } = (theme ? value : {}) as { key?: unknown };
    return theme && typeof key === 'string' && /^[a-z0-9-]{1,36}$/.test(key) ? { key, ...theme } : null;
}

/** `crypto.randomUUID` is only there with https, and a panel can be opened by its address. */
export const newKey = () =>
    Array.from(crypto.getRandomValues(new Uint8Array(16)), (byte) => byte.toString(16).padStart(2, '0')).join('');

/** From before there was a list. Every browser that has this theme gives it the same key, so it is there once. */
export const withOldKey = (theme: Theme): OwnTheme => ({
    key: `old-${[theme.page, theme.card, theme.accent].join('').replaceAll('#', '').toLowerCase()}${theme.cards[0]}`,
    ...theme,
});

export function withoutKey({ name, base, page, card, accent, cards, corners, menu }: OwnTheme): Theme {
    return { name, base, page, card, accent, cards, ...(corners && { corners }), ...(menu && { menu }) };
}
