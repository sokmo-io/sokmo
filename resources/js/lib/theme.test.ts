import { readdirSync, readFileSync } from 'node:fs';

import { describe, expect, it } from 'vite-plus/test';

import { faces } from '@/components/appearance/Die';

import { alike, surprise } from './surprise';
import {
    isThemeName,
    asOwnTheme,
    asTheme,
    baseOf,
    bearsStates,
    BRAND,
    cardStyles,
    contrast,
    derive,
    isHex,
    defaults,
    MARK,
    menuLook,
    movedAccent,
    oldTones,
    over,
    paintOf,
    parseTheme,
    printTheme,
    readyAccents,
    readyTheme,
    readyThemes,
    settle,
    states,
    TEXT,
    toHex,
    toOklch,
    withoutKey,
    type Base,
    type MenuColour,
    type Theme,
} from './theme';

const css = readFileSync('resources/css/app.css', 'utf8');
/** The tokens that app.css gives this base. */
function tokens(base: Base, tone = ''): Record<string, string> {
    const block = (head: string) => {
        const at = css.indexOf(`\n${head} {`);
        return css.slice(at, css.indexOf('\n}', at));
    };
    const all = block(`[data-theme='${base}']`) + (tone && block(`[data-theme='dark'][data-tone='${tone}']`));
    const own = Object.fromEntries([...all.matchAll(/(--s-[a-z0-9-]+):\s*([^;]+);/g)].map((row) => [row[1], row[2]]));
    return Object.fromEntries(
        Object.entries(own).map(([name, value]) => [name, own[/^var\((.+)\)$/.exec(value)?.[1] ?? ''] ?? value]),
    );
}

/** What somebody can pick by accident or on purpose: no contrast, all contrast, and the loudest colours. */
const hostile = ['#000000', '#ffffff', '#808080', '#ff0000', '#00ff00', '#0000ff', '#ffff00', '#ff00ff', '#7f7f00'];
const everyTheme: Theme[] = (['dark', 'light'] as const).flatMap((base) =>
    hostile.flatMap((page) =>
        hostile.flatMap((card) =>
            cardStyles.map((cards) => ({
                name: 'x',
                base,
                page,
                card,
                accent: hostile[(hostile.indexOf(page) + hostile.indexOf(card)) % hostile.length],
                cards,
            })),
        ),
    ),
);
let seed = 228;
/** What "Surprise me" makes, the same in every run. */
const surprises: Theme[] = [];
for (let i = 0; i < 1000; i++)
    surprises.push(surprise({ before: surprises, chance: () => (seed = (seed * 48271) % 2147483647) / 2147483647 }));

const worked = new Map(everyTheme.map((theme) => [theme, derive(theme)]));
const named = (theme: Theme) => `${theme.base} ${theme.page} ${theme.card} ${theme.accent} ${theme.cards}`;

const surfaces = ['canvas', 'sunken', 'menu', 'panel', 'head', 'subtle', 'raised', 'overlay', 'control', 'card-top'];
const words = ['fg', 'fg-2', 'fg-muted', 'fg-subtle', 'accent-fg'];

const accents = [...hostile, ...readyAccents.map(({ colour }) => colour)];
/** What arrives on the page, and not only what is worked out: the stylesheet with the painted colours over it. */
const arriving = [
    ...readyThemes.flatMap((theme) => accents.map((accent) => ({ theme: { ...theme, accent }, own: false }))),
    ...everyTheme.map((theme) => ({ theme, own: true })),
    ...surprises.map((theme) => ({ theme, own: true })),
    // Found among 40,000 at random: here the grey of a chosen row is the hardest ground for muted text.
    {
        theme: { ...everyTheme[0], page: '#74f14e', card: '#4614a2', accent: '#413ba0', cards: 'raised' as const },
        own: true,
    },
].map(({ theme, own }) => {
    const paint = paintOf(theme, own);
    const all: Record<string, string> = { ...tokens(theme.base, paint?.tone), ...paint?.set };
    return { theme, at: (name: string) => all[`--s-${name}`] };
});
/** What is seen when this token lies on that colour. */
function laid(token: string, ground: string): string {
    const parts = /^rgb\((\d+) (\d+) (\d+) \/ ([\d.]+)\)$/.exec(token);
    if (!parts) return token;
    const hex = parts.slice(1, 4).map((part) => Number(part).toString(16).padStart(2, '0'));
    return over(`#${hex.join('')}`, Number(parts[4]), ground);
}
/** The parts of the stylesheet where quiet text becomes muted text. */
const quietRules = css
    .split('}')
    .filter((rule) => rule.includes('--color-fg-subtle: var(--s-fg-muted);'))
    .join();

describe('the colour maths', () => {
    it('knows the contrast of black on white, of a colour on itself, and either way round', () => {
        expect(contrast('#000000', '#ffffff')).toBeCloseTo(21, 5);
        expect(contrast('#767676', '#ffffff')).toBeCloseTo(4.54, 2);
        expect(contrast('#ffffff', '#767676')).toBeCloseTo(4.54, 2);
        expect(contrast('#123456', '#123456')).toBe(1);
    });

    it('comes back from OKLCH with the same colour', () => {
        for (const hex of [...hostile, BRAND, '#07080a', '#010203', '#fefdfc']) expect(toHex(toOklch(hex))).toBe(hex);
    });

    it('keeps the hue and lightness of a colour that no screen can show', () => {
        const [L, C, H] = toOklch(toHex([0.6, 0.4, 150]));
        expect(L).toBeCloseTo(0.6, 2);
        expect(Math.abs(H - 150)).toBeLessThan(1.5);
        expect(C).toBeLessThan(0.25);
    });

    it('never writes anything but six digits, also past black and white', () => {
        for (const l of [-1, 0, 0.001, 0.999, 1, 3]) expect(isHex(toHex([l, 0.2, 40]))).toBe(true);
    });
});

describe('any colours at all', () => {
    it('keep every word at 4.5:1 on every surface', () => {
        for (const theme of everyTheme) {
            const { set } = worked.get(theme)!;
            for (const word of words)
                for (const surface of surfaces) {
                    const ratio = contrast(set[`--s-${word}`], set[`--s-${surface}`]);
                    if (ratio < TEXT) expect.fail(`${named(theme)}: ${word} on ${surface} is ${ratio.toFixed(2)}`);
                }
        }
    });

    it('keep words readable on a chosen card, on a badge there, and on the colour of every state', () => {
        for (const theme of everyTheme) {
            const { set } = worked.get(theme)!;
            const tint = theme.base === 'dark' ? 0.12 : 0.1;
            const hold = (word: string, ground: string, where: string) => {
                const ratio = contrast(set[`--s-${word}`], ground);
                if (ratio < TEXT) expect.fail(`${named(theme)}: ${word} on ${where} is ${ratio.toFixed(2)}`);
            };
            for (const surface of ['canvas', 'panel', 'card-top', 'overlay']) {
                const under = set[`--s-${surface}`];
                const chosen = over(set['--s-brand-mark'], tint, under);
                hold('fg-muted', chosen, `a chosen ${surface}`);
                hold('accent-fg', over(set['--s-brand-mark'], tint, chosen), `a badge on a chosen ${surface}`);
                for (const [state, [, colour, alpha]] of Object.entries(states[theme.base].text))
                    hold('fg-muted', over(colour, alpha, under), `${state} on ${surface}`);
            }
        }
        // Quiet text is weaker than that, so it becomes muted text there.
        for (const name of ['accent', ...Object.keys(states.dark.text)])
            expect(quietRules).toContain(`.bg-${name}-muted`);
    });

    it('arrive on the page so that words are readable on a chosen card or row and under the pointer', () => {
        for (const { theme, at } of arriving)
            for (const surface of ['canvas', 'panel', 'card-top', 'menu', 'overlay'])
                for (const tint of ['accent-muted', 'selected', 'hover'])
                    for (const word of ['fg', 'fg-2', 'fg-muted', 'accent-fg']) {
                        const ratio = contrast(at(word), laid(at(tint), at(surface)));
                        if (ratio < TEXT)
                            expect.fail(`${named(theme)}: ${word} on ${tint} on ${surface} is ${ratio.toFixed(2)}`);
                    }
        for (const place of [
            '.bg-selected',
            '.has-checked\\:bg-accent-muted:has(:checked)',
            '.has-checked\\:tint-chosen:has(:checked)',
            "[aria-current='page']",
            '.hover\\:bg-hover:hover',
        ])
            expect(quietRules).toContain(place);
    });

    it('put the colour of a chosen card over the light of a raised one', () => {
        const face = css.slice(css.indexOf('@utility card-face {'));
        const layers = face.slice(0, face.indexOf(';'));
        expect(layers.indexOf('var(--card-tint')).toBeGreaterThan(0);
        expect(layers.indexOf('var(--card-tint')).toBeLessThan(layers.indexOf('var(--card-fill'));
    });

    it('keep the words of every state readable on a chosen row and on a badge there', () => {
        for (const theme of everyTheme) {
            const { set } = worked.get(theme)!;
            const dark = theme.base === 'dark';
            for (const [state, [text, tint, alpha]] of Object.entries(states[theme.base].text)) {
                // The stylesheet mixes some of them with the main text there.
                const share = new RegExp(`--color-${state}-fg: color-mix\\(in srgb, var\\(--s-${state}-fg\\) (\\d+)%`);
                const kept = Number(share.exec(css)?.[1] ?? 100) / 100;
                const word = over(text, kept, set['--s-fg']);
                const hold = (ground: string, where: string) => {
                    const ratio = contrast(word, ground);
                    if (ratio < TEXT) expect.fail(`${named(theme)}: ${state} on ${where} is ${ratio.toFixed(2)}`);
                };
                hold(over(tint, alpha, set['--s-panel']), 'its badge');
                for (const surface of ['canvas', 'panel', 'card-top', 'overlay', 'menu']) {
                    const under = set[`--s-${surface}`];
                    hold(over(set['--s-fg'], dark ? 0.09 : 0.08, under), `a chosen row on ${surface}`);
                    hold(over(set['--s-brand-mark'], dark ? 0.12 : 0.1, under), `a chosen item on ${surface}`);
                }
            }
        }
        // The tint of a badge lies on the card there, not on the chosen row.
        for (const state of Object.keys(states.dark.text))
            expect(css).toContain(`--s-${state}-chosen: color-mix(in srgb, var(--s-${state}-fg) 12%, var(--s-panel));`);
    });

    it('keep the words of the main button at 4.5:1, also under the pointer, and the button at 3:1', () => {
        for (const theme of everyTheme) {
            const { set } = worked.get(theme)!;
            for (const fill of ['accent', 'accent-hover', 'accent-active'])
                expect(contrast(set[`--s-${fill}`], set['--s-on-accent']), named(theme)).toBeGreaterThanOrEqual(TEXT);
            expect(contrast(set['--s-accent'], set['--s-panel']), named(theme)).toBeGreaterThanOrEqual(MARK);
        }
    });

    it('keep marks and the ring around a field at 3:1', () => {
        for (const theme of everyTheme) {
            const { set } = worked.get(theme)!;
            for (const mark of ['ring', 'brand-mark', 'cell-none', 'cell-neutral', 'cell-quiet'])
                expect(
                    contrast(set[`--s-${mark}`], set['--s-panel']),
                    `${named(theme)} ${mark}`,
                ).toBeGreaterThanOrEqual(MARK);
        }
    });

    const greyCard: Theme = { ...readyTheme('dark'), page: '#07080a', card: '#1f1f1f' };

    it('leave every state readable on the page, the card, a dialog and a part of a card, also on its tint', () => {
        for (const theme of [...everyTheme, greyCard]) {
            const { set } = worked.get(theme) ?? derive(theme);
            for (const surface of ['canvas', 'panel', 'overlay', 'card-top', 'subtle'])
                expect(bearsStates(theme.base, set[`--s-${surface}`]), `${named(theme)} ${surface}`).toBe(true);
        }
        for (const [base, tone] of [['dark'], ['dark', 'dark'], ['light']] as [Base, string?][])
            for (const surface of ['canvas', 'panel', 'overlay', 'subtle'])
                expect(bearsStates(base, tokens(base, tone)[`--s-${surface}`]), `${base} ${tone} ${surface}`).toBe(
                    true,
                );
    });

    it('count the words of a state in the contrast that the page tells', () => {
        for (const theme of [...everyTheme, greyCard]) {
            const { set, text } = worked.get(theme) ?? derive(theme);
            for (const [word, tint, alpha] of Object.values(states[theme.base].text)) {
                const ground = over(tint, alpha, set['--s-subtle']);
                expect(contrast(word, ground), named(theme)).toBeGreaterThanOrEqual(text);
            }
        }
    });

    it('leave the words of a state readable on its own tint', () => {
        for (const theme of everyTheme) {
            const { set } = worked.get(theme)!;
            for (const surface of ['canvas', 'panel'])
                for (const [text, tint, alpha] of Object.values(states[theme.base].text)) {
                    const ground = over(tint, alpha, set[`--s-${surface}`]);
                    expect(contrast(text, ground), `${named(theme)} ${surface} ${text}`).toBeGreaterThanOrEqual(TEXT);
                }
        }
    });

    it('make a calm page and card, however loud the colour was', () => {
        for (const theme of everyTheme) {
            const { page, card } = settle(theme);
            for (const hex of [page, card])
                expect(toOklch(hex)[1], named(theme)).toBeLessThan(theme.base === 'dark' ? 0.075 : 0.05);
        }
    });

    it('make a card that is lighter than its page', () => {
        for (const theme of everyTheme) {
            const { page, card } = settle(theme);
            expect(contrast(page, card), named(theme)).toBeGreaterThanOrEqual(theme.cards === 'flat' ? 1.2 : 1.05);
            expect(contrast(card, '#000000'), named(theme)).toBeGreaterThan(contrast(page, '#000000'));
        }
    });

    it('give a field an edge that shows on a card and in a dialog', () => {
        for (const theme of [...everyTheme, ...readyThemes]) {
            const { set } = derive(theme);
            for (const ground of ['--s-panel', '--s-card-top', '--s-overlay'])
                expect(contrast(set['--s-control-line'], set[ground]), JSON.stringify(theme)).toBeGreaterThanOrEqual(3);
        }
        const dark = tokens('dark', 'dark');
        expect(contrast(dark['--s-control-line'], dark['--s-overlay'])).toBeGreaterThanOrEqual(3);
    });

    it('never touch a state', () => {
        const kept = /^--s-(success|attention|danger|info|cell-(ok|warn|bad|info))/;
        for (const theme of everyTheme)
            expect(Object.keys(derive(theme).set).filter((name) => kept.test(name))).toEqual([]);
    });
});

describe('a colour that has to move', () => {
    const hard = { ...readyTheme('raised'), page: '#3a2f55', card: '#3b3056' };

    it('is named with where it went and why', () => {
        const { moved, page, card } = settle(hard);
        expect(moved).toEqual([
            { part: 'page', from: '#3a2f55', to: page, now: 'darker', why: 'read' },
            { part: 'card', from: '#3b3056', to: card, now: 'darker', why: 'read' },
        ]);
    });

    it.each([
        ['a page as light as its card', { page: '#151a21' }, { part: 'page', now: 'darker', why: 'apart' }],
        ['a loud page', { page: '#02002e' }, { part: 'page', now: 'calmer', why: 'calm' }],
        ['a page by day that is too dark', { base: 'light', page: '#c9b8f5', card: '#ffffff' }, { now: 'lighter' }],
    ] as const)('says what happened to %s', (_, colours, said) => {
        expect(settle({ ...readyTheme('raised'), ...colours }).moved).toEqual([expect.objectContaining(said)]);
    });

    it('goes to the nearest that will do, not to black', () => {
        const { card } = settle(hard);
        expect(toOklch(card)[0]).toBeGreaterThan(0.2);
        const [L, C, H] = toOklch(card);
        expect(bearsStates('dark', toHex([L + 0.02, C, H]))).toBe(false);
    });

    it('keeps its hue and, in the dark, nearly all of its colour', () => {
        for (const part of ['page', 'card'] as const) {
            const [was, is] = [toOklch(hard[part]), toOklch(settle(hard)[part])];
            expect(Math.abs(is[2] - was[2])).toBeLessThan(8);
            expect(is[1]).toBeGreaterThan(was[1] * 0.9);
        }
    });

    it('does not move when it is good', () => {
        for (const theme of readyThemes) expect(settle(theme).moved, theme.name).toEqual([]);
    });
});

describe('an accent', () => {
    it('is named wherever it is another colour than the chosen one, however little', () => {
        for (const theme of [...readyThemes, ...oldTones])
            for (const accent of [...accents, '#a0a0a0', '#A0A0A0'])
                for (const own of [false, true]) {
                    const { set, neutral } = derive({ ...theme, accent }, own);
                    const now = ['accent-fg', 'brand-mark', ...(neutral ? [] : ['accent'])].map((n) => set[`--s-${n}`]);
                    const told = movedAccent({ ...theme, accent }, own).map(({ colour }) => colour);
                    expect(told).toEqual([...new Set(now.filter((colour) => colour !== accent.toLowerCase()))]);
                }
        expect(movedAccent(readyTheme('light')).flatMap(({ parts }) => parts)).toContain('marks');
        const small = movedAccent({ ...readyTheme('raised'), accent: '#a0a0a0' });
        expect(small).toHaveLength(1);
        expect(contrast(small[0].colour, '#a0a0a0')).toBeLessThan(1.15);
        expect(small[0].parts).toEqual(['words']);
    });

    it('that looks like a state is named', () => {
        const like = (accent: string) => derive({ ...readyTheme('dark'), accent }).like;
        expect(like('#ff5b5b')).toBe('down');
        expect(like('#e3b055')).toBe('slow');
        expect(like('#45cc8a')).toBe('up');
        expect(like('#7cb0ff')).toBe('deploying');
        expect(like('#808080')).toBeNull();
        for (const { colour, name } of readyAccents) expect(like(colour), name).toBeNull();
    });

    it('colours the main button, but not with Sokmo’s own in a ready theme or in an old tone', () => {
        const button = (theme: Theme, own?: boolean) => {
            const { set, neutral } = derive(theme, own);
            const loud = toOklch(set['--s-accent'])[1] > 0.05;
            expect(neutral).toBe(!loud);
            return loud;
        };
        for (const theme of readyThemes) {
            expect(button(theme), theme.name).toBe(false);
            expect(button({ ...theme, accent: '#7c7ff2' }), theme.name).toBe(true);
            expect(button(theme, true), theme.name).toBe(true);
        }
        for (const theme of oldTones) {
            expect(button(theme, true), theme.name).toBe(false);
            expect(button({ ...theme, page: '#0c0a10' }, true), theme.name).toBe(true);
        }
    });

    it('of Sokmo keeps the words of the main button readable in every theme of one’s own', () => {
        for (const theme of [...everyTheme, ...readyThemes]) {
            const { set } = derive({ ...theme, accent: BRAND }, true);
            for (const fill of ['accent', 'accent-hover', 'accent-active'])
                expect(contrast(set[`--s-${fill}`], set['--s-on-accent']), named(theme)).toBeGreaterThanOrEqual(TEXT);
        }
    });
});

describe('the stylesheet', () => {
    it.each(['dark', 'light'] as const)('has the default theme as it is worked out here (%s)', (base) => {
        const kept = tokens(base);
        for (const [name, value] of Object.entries(derive(readyTheme(defaults[base])).set))
            expect(kept[name], name).toBe(value);
    });

    it('shows an old tone at once as the theme that is made of it', () => {
        for (const tone of oldTones) {
            const kept = tokens('dark', tone.name.toLowerCase());
            for (const [name, value] of Object.entries(derive(tone, true).set))
                expect(kept[name], `${tone.name} ${name}`).toBe(value);
        }
    });

    it('has the page and card of Dark', () => {
        const dark = tokens('dark', 'dark');
        expect([dark['--s-canvas'], dark['--s-panel']]).toEqual([readyTheme('dark').page, readyTheme('dark').card]);
    });

    it.each(['dark', 'light'] as const)('has the same words for the states as here (%s)', (base) => {
        const kept = tokens(base);
        for (const [state, [text]] of Object.entries(states[base].text)) expect(kept[`--s-${state}-fg`]).toBe(text);
    });

    it('can be read in each of its own themes', () => {
        for (const [base, tone] of [['dark'], ['dark', 'dark'], ['light']] as [Base, string?][]) {
            const own = tokens(base, tone);
            for (const word of words)
                for (const surface of surfaces)
                    expect(
                        contrast(own[`--s-${word}`], own[`--s-${surface}`]),
                        `${base} ${tone} ${word} ${surface}`,
                    ).toBeGreaterThanOrEqual(TEXT);
        }
    });
});

describe('what is painted', () => {
    it('is nothing for the themes of the stylesheet, and only the accent when only that differs', () => {
        expect(paintOf(readyTheme('raised'))).toBeNull();
        expect(paintOf(readyTheme('light'))).toBeNull();
        expect(paintOf(readyTheme('dark'))).toEqual({ cards: 'outlined', tone: 'dark', set: {} });
        for (const id of ['raised', 'light', 'dark'] as const)
            for (const paint of [paintOf({ ...readyTheme(id), accent: '#7c7ff2' }), paintOf(readyTheme(id), true)]) {
                expect(Object.keys(paint!.set)).toContain('--s-accent');
                expect(Object.keys(paint!.set)).not.toContain('--s-canvas');
            }
    });

    it('is only names and plain colours', () => {
        for (const theme of everyTheme)
            for (const [name, value] of Object.entries(paintOf(theme)?.set ?? {})) {
                expect(name).toMatch(/^--s-[a-z0-9-]+$/);
                expect(value).toMatch(/^(#[0-9a-f]{6}|rgb\(\d+ \d+ \d+ \/ 0\.\d+\))$/);
            }
    });
});

describe('the corners of a theme', () => {
    const raised = readyTheme('raised');
    const css = readFileSync('resources/css/app.css', 'utf8');
    const block = (start: string) =>
        Object.fromEntries(
            Array.from(
                css
                    .slice(css.indexOf(start), css.indexOf('}', css.indexOf(start)))
                    .matchAll(/(--radius[a-z-]*): (\d+)px;/g),
                ([, name, px]) => [name, Number(px)],
            ),
        );

    it('are painted when they are not normal, also where nothing else is', () => {
        expect(paintOf(raised)).toBeNull();
        expect(paintOf({ ...raised, corners: 'round' })).toEqual({ cards: 'raised', corners: 'round', set: {} });
        expect(paintOf({ ...readyTheme('dark'), corners: 'sharp' })).toMatchObject({ tone: 'dark', corners: 'sharp' });
        expect(paintOf(readyTheme('harbour'))).not.toHaveProperty('corners');
    });

    it('have every step in each kind, and Normal is what the stylesheet has without one', () => {
        const [plain, normal, sharp, round] = [
            '@theme {',
            "[data-corners='normal']",
            "[data-corners='sharp']",
            "[data-corners='round']",
        ].map(block);
        expect(Object.keys(plain)).toHaveLength(9);
        expect(normal).toEqual(plain);
        expect([Object.keys(sharp), Object.keys(round)]).toEqual([Object.keys(plain), Object.keys(plain)]);
        for (const [name, px] of Object.entries(plain)) {
            expect(sharp[name], name).toBeLessThan(px);
            expect(round[name], name).toBeGreaterThan(px);
        }
        // What fills a card ends where the line around the card begins.
        for (const one of [plain, sharp, round]) expect(one['--radius-inner']).toBe(one['--radius-lg'] - 1);
    });

    it('reach every box: none has a number of its own', () => {
        const fixed = (readdirSync('resources/js', { recursive: true, encoding: 'utf8' }) as string[])
            .filter((file) => file.endsWith('.tsx') && !file.endsWith('.test.tsx'))
            .flatMap((file) =>
                Array.from(
                    readFileSync(`resources/js/${file}`, 'utf8').matchAll(
                        /\brounded(?:-[a-z]+)?-\[(\d+(?:\.\d+)?)px\]/g,
                    ),
                )
                    // Marks, such as one bar of a chart, are too small to have a corner that anybody chooses.
                    .filter(([, px]) => Number(px) > 3)
                    .map(([name]) => `${file}: ${name}`),
            );
        expect(fixed).toEqual([]);
        // A class beside .ui-cell would win over the corners that the stylesheet gives it.
        for (const chart of ['CellGrid', 'Heatmap']) {
            const cell = /'[^']*\bui-cell [^']*'/.exec(
                readFileSync(`resources/js/components/charts/${chart}.tsx`, 'utf8'),
            );
            expect(cell?.[0], chart).toBeDefined();
            expect(cell?.[0], chart).not.toContain('rounded');
        }
    });
});

describe('the colours of the menu', () => {
    const raised = readyTheme('raised');
    const paper = readyTheme('paper');
    const look = (menu: string, theme: Theme = paper) => menuLook({ ...theme, menu: menu as MenuColour })!;

    it('are not there when it is quiet, and never in what is painted', () => {
        expect(menuLook(paper)).toBeNull();
        expect(paintOf({ ...raised, menu: '#14213a' })).toBeNull();
    });

    it('are a deep shade of the accent, beside a light page too', () => {
        for (const theme of [raised, paper])
            for (const { colour: accent } of readyAccents) {
                const { base, colour, moved } = look('accent', { ...theme, accent });
                expect([base, moved]).toEqual(['dark', null]);
                const [L, C, H] = toOklch(colour);
                expect(L, accent).toBeGreaterThan(0.2);
                expect(L, accent).toBeLessThan(0.32);
                const [, strong, hue] = toOklch(accent);
                if (strong > 0.05) {
                    expect(C, accent).toBeGreaterThan(0.03);
                    expect(Math.abs(((H - hue + 540) % 360) - 180), accent).toBeLessThan(12);
                }
            }
    });

    it('stay as they were chosen when they can be read, also where a card would not stand out', () => {
        for (const menu of ['#14213a', '#0f1b34', '#f3e9d2', '#ffffff', '#000000'])
            expect([look(menu).colour, look(menu).set['--s-menu'], look(menu).moved]).toEqual([menu, menu, null]);
        expect(look('#14213a').base).toBe('dark');
        expect(look('#f3e9d2', raised).base).toBe('light');
    });

    it('move when words could not be read, or when they are too strong, and say so', () => {
        expect(look('#1b2a4a').moved).toMatchObject({ from: '#1b2a4a', now: 'darker', why: 'read' });
        expect(look('#ff0000').moved).toMatchObject({ now: 'lighter', why: 'read' });
        const strong = look(toHex([0.2, 0.09, 330])).moved;
        expect(strong).toMatchObject({ now: 'calmer', why: 'calm' });
        expect(look('#1b2a4a').moved!.to).toBe(look('#1b2a4a').colour);
    });

    it('keep every word readable: on the menu, on its chosen row, on a badge there and under the pointer', () => {
        const all = [...hostile, ...hostile.map((one) => over(one, 0.3, '#14213a')), '#14213a', '#f3e9d2', 'accent'];
        for (const theme of [raised, paper])
            for (const accent of accents)
                for (const menu of all) {
                    const { base, colour, set } = look(menu, { ...theme, accent });
                    const hold = (word: string, ground: string, where: string) => {
                        const ratio = contrast(word, ground);
                        if (ratio < TEXT) expect.fail(`${menu} ${accent}: ${where} is ${ratio.toFixed(2)}`);
                    };
                    const row = laid(set['--s-accent-muted'], colour);
                    for (const word of ['fg', 'fg-2', 'fg-muted', 'accent-fg']) {
                        hold(set[`--s-${word}`], colour, word);
                        hold(set[`--s-${word}`], row, `${word} on the chosen row`);
                        hold(set[`--s-${word}`], laid(set['--s-hover'], colour), `${word} under the pointer`);
                    }
                    for (const [state, [word, tint, alpha]] of Object.entries(states[base].text)) {
                        hold(word, colour, state);
                        hold(word, over(tint, alpha, colour), `a badge ${state}`);
                    }
                    // The line of the chosen row, and the dot of a state on a phone.
                    for (const mark of [set['--s-brand-mark'], ...states[base].marks])
                        expect(contrast(mark, colour), `${menu} ${accent} ${mark}`).toBeGreaterThanOrEqual(MARK);
                }
    });

    it('keep a count readable on the chosen row and under the pointer, in the colour of every state', () => {
        // How much of the colour of a state is left on a chosen row, as the stylesheet mixes it.
        const left = (name: string) =>
            Number(
                new RegExp(`--color-${name}-fg: color-mix\\(in srgb, var\\(--s-${name}-fg\\) (\\d+)%`).exec(css)?.[1] ??
                    100,
            ) / 100;
        expect(left('danger')).toBeLessThan(1);
        const menus = [
            ...hostile,
            '#14213a',
            '#0f1b34',
            '#1f1f1f',
            '#202020',
            '#f3e9d2',
            '#1b2a4a',
            '#3b0a0a',
            'accent',
        ];
        for (const theme of [raised, paper])
            for (const accent of accents)
                for (const menu of menus) {
                    const { base, colour, set } = look(menu, { ...theme, accent });
                    const token = (name: string) => set[`--s-${name}`] ?? tokens(base)[`--s-${name}`];
                    const [row, hover] = ['accent-muted', 'hover'].map((name) => laid(token(name), colour));
                    for (const [state, [word, tint, alpha]] of Object.entries(states[base].text)) {
                        const strong = over(word, left(state), token('fg'));
                        const solid = base === 'dark' ? over(word, 0.12, token('panel')) : tint;
                        for (const [where, ratio] of [
                            ['on the chosen row', contrast(strong, solid)],
                            ['under the pointer', contrast(strong, solid)],
                            ['on the plain menu', contrast(word, over(tint, alpha, colour))],
                        ] as const)
                            if (ratio < TEXT)
                                expect.fail(
                                    `${menu} ${accent} ${theme.base}: ${state} ${where} is ${ratio.toFixed(2)}`,
                                );
                        // The dot of a narrow menu.
                        for (const ground of [row, hover])
                            expect(contrast(strong, ground)).toBeGreaterThanOrEqual(MARK);
                    }
                }
        // That these are the colours: the menu's own theme says which badge it is, and not one further out.
        for (const base of ['dark', 'light'] as const)
            for (const state of Object.keys(states[base].text))
                expect(tokens(base)[`--s-${state}-chosen`], `${base} ${state}`).toBe(
                    base === 'dark'
                        ? `color-mix(in srgb, var(--s-${state}-fg) 12%, var(--s-panel))`
                        : tokens(base)[`--s-${state}-muted`],
                );
        for (const start of ["[aria-current='page'],", "[aria-label='Main'] .hover\\:bg-hover:hover"]) {
            const rule = css.slice(css.lastIndexOf('}', css.indexOf(start)), css.indexOf('}', css.indexOf(start)));
            for (const state of Object.keys(states.dark.text))
                expect(rule, start).toContain(`--color-${state}-muted: var(--s-${state}-chosen);`);
        }
    });

    it('say that a grey one was made darker or lighter, and never calmer', () => {
        expect(look('#212121').moved).toMatchObject({ to: '#202020', now: 'darker', why: 'read' });
        for (let grey = 0; grey < 256; grey++) {
            const { moved } = look(`#${grey.toString(16).padStart(2, '0').repeat(3)}`);
            if (moved) expect(moved.now).toBe(moved.to > moved.from ? 'lighter' : 'darker');
        }
    });

    it('reach everything in the menu: its class names each colour of Tailwind again', () => {
        const names = (start: string) =>
            Array.from(
                css
                    .slice(css.indexOf(start), css.indexOf('\n}', css.indexOf(start)))
                    .matchAll(/^ {4}(--color-[a-z0-9-]+: var\(--s-[a-z0-9-]+\));$/gm),
                ([, line]) => line,
            );
        const known = names('\n@theme {');
        expect(known.length).toBeGreaterThan(60);
        expect(names('\n.own-colours {')).toEqual(known);
    });
});

describe('a theme from "Surprise me"', () => {
    const all = surprises.map((theme) => ({ theme, page: derive(theme, true), menu: menuLook(theme) }));

    it('has a button whose three faces can be told apart where it stands: on a card, and in the theme it brought', () => {
        const made = new Set(surprises);
        const ready = new Set(readyThemes.map(({ name }) => name));
        const weak: string[] = [];
        for (const { theme, at } of arriving) {
            if (!made.has(theme) && !ready.has(theme.name)) continue;
            for (const card of [at('panel'), at('card-top') ?? at('panel')]) {
                const grounds = [
                    card,
                    laid(at('hover'), card),
                    made.has(theme) ? laid(at('accent-muted'), card) : at('canvas'),
                ];
                for (const ground of grounds)
                    for (const [colour] of faces)
                        if (contrast(colour, ground) < MARK) weak.push(`${colour} on ${ground}, ${theme.name}`);
            }
        }
        expect(weak).toEqual([]);
    });

    it('needs no colour that had to move, and its accent does not look like a state', () => {
        const faults = all.filter(
            ({ theme, page, menu }) =>
                page.moved.length || page.like !== null || menu?.moved || movedAccent(theme, true).length,
        );
        expect(faults.map(({ theme }) => theme)).toEqual([]);
    });

    it('never changes the colour of a state, on the page or in its menu', () => {
        const state = /^--s-(success|attention|danger|info|done|violet|cell-(ok|bad|warn|info))/;
        expect(Object.keys(tokens('dark')).filter((name) => state.test(name)).length).toBeGreaterThan(15);
        const set = new Set(all.flatMap(({ page, menu }) => Object.keys({ ...page.set, ...menu?.set })));
        expect([...set].filter((name) => state.test(name))).toEqual([]);
    });

    it('is never nearly the one before', () => {
        for (const [at, theme] of surprises.entries()) if (at) expect(alike(theme, surprises[at - 1])).toBe(false);
    });
});

describe('a theme as text', () => {
    const good = printTheme({ ...readyTheme('harbour'), name: 'Kopi & Teh (malam)' });

    it('comes back the same', () => {
        for (const { id: _, ...theme } of readyThemes)
            expect(parseTheme(printTheme(theme))).toEqual({ theme, problems: [], skipped: [] });
        expect(parseTheme(good.replaceAll('\n', '\r\n')).theme?.name).toBe('Kopi & Teh (malam)');
        const { id: _, ...paper } = readyTheme('paper');
        for (const corners of ['sharp', 'round'] as const)
            expect(parseTheme(printTheme({ ...paper, corners })).theme).toEqual({ ...paper, corners });
        for (const menu of ['accent', '#14213a'] as const)
            expect(parseTheme(printTheme({ ...paper, menu }))).toEqual({
                theme: { ...paper, menu },
                problems: [],
                skipped: [],
            });
    });

    it.each([
        'red',
        '#fff',
        '#12345678',
        'url(https://example.com/x)',
        'var(--s-fg)',
        '#111111;} body{display:none',
        'expression(alert(1))',
        '#11111g',
        ' #111111',
        '',
    ])('refuses “%s” as a colour and names the line', (value) => {
        const { theme, problems } = parseTheme(good.replace('#132136', value));
        expect(theme).toBeNull();
        expect(problems).toHaveLength(1);
        expect(problems[0].line).toBe(6);
        expect(problems[0].message).toMatch(/is not a colour\. Write card like #1a2b3c\./);
    });

    it('names what it does not know and leaves it out', () => {
        const more = good
            .replace('[colors]', 'version = 2\n[colors]\nshadow = "url(https://example.com)"\n__proto__ = "#111111"')
            .concat('[constructor]\nanything at all\n');
        const { theme, problems, skipped } = parseTheme(more);
        expect(problems).toEqual([]);
        expect(skipped.map((one) => one.message)).toEqual([
            'Sokmo does not know “version”.',
            'Sokmo does not know “shadow”.',
            'Sokmo does not know “__proto__”.',
            'Sokmo does not know [constructor].',
        ]);
        expect(Object.keys(theme!).sort()).toEqual(['accent', 'base', 'card', 'cards', 'name', 'page']);
    });

    it.each([
        ['a colour twice', good.replace('[cards]', 'card = "#222222"\n[cards]'), /“card” is there twice/],
        ['a colour that is missing', good.replace(/^accent.*$/m, ''), /The colour “accent” is missing/],
        ['a value without quotes', good.replace('"#132136"', '#132136'), /not a name with a value in quotes/],
        ['another card style', good.replace('"outlined"', '"glass"'), /“glass” is not a card style/],
        [
            'another kind of corner',
            good.replace('base', 'corners = "9999px"\nbase'),
            /“9999px” is not a kind of corner/,
        ],
        [
            'another menu',
            good.replace('base', 'menu = "red"\nbase'),
            /“red” is not a colour for the menu\. Write quiet/,
        ],
        ['CSS as the menu', good.replace('base', 'menu = "#111111;x"\nbase'), /is not a colour for the menu/],
        ['another base', good.replace('"dark"', '"sepia"'), /“sepia” is not a base/],
        ['markup in the name', good.replace('Kopi & Teh (malam)', '<img src=x>'), /The name can have/],
        ['a name of 41 letters', good.replace('Kopi & Teh (malam)', 'a'.repeat(41)), /The name can have/],
        ['a whole book', good + '#'.repeat(5000), /too long/],
        ['nothing', '', /is missing/],
    ])('refuses %s', (_, text, message) => {
        const { theme, problems } = parseTheme(text);
        expect(theme).toBeNull();
        expect(problems[0].message).toMatch(message);
    });

    it('has normal corners when it says so or says nothing, and then does not write it', () => {
        expect(good).not.toContain('corners');
        const { theme } = parseTheme(good.replace('base', 'corners = "normal"\nbase'));
        expect(theme).toEqual(parseTheme(good).theme);
        expect(theme).not.toHaveProperty('corners');
    });

    it('has a quiet menu when it says so or says nothing, and then does not write it', () => {
        expect(good).not.toContain('menu');
        expect(parseTheme(good).theme).not.toHaveProperty('menu');
        expect(parseTheme(good.replace('base', 'menu = "quiet"\nbase'))).toEqual(parseTheme(good));
        expect(parseTheme(good.replace('base', 'menu = "#F3E9D2"\nbase')).theme?.menu).toBe('#f3e9d2');
    });

    it('works out dark or light from the page when the text does not say', () => {
        expect(parseTheme(good.replace('base = "dark"\n', '')).theme?.base).toBe('dark');
        expect(baseOf('#f6efe6')).toBe('light');
    });
});

it('takes the same names as the server', () => {
    // tests/accounts/look.rs reads the same list.
    const { good, bad } = JSON.parse(readFileSync('tests/fixtures/theme-names.json', 'utf8')) as Record<
        string,
        string[]
    >;
    expect(good.filter((name) => !isThemeName(name))).toEqual([]);
    expect(bad.filter(isThemeName)).toEqual([]);
});

it('takes nothing from the browser’s store that is not a whole theme', () => {
    const { id: _, ...theme } = readyTheme('paper');
    expect(asTheme({ ...theme, extra: 1 })).toEqual(theme);
    // A kind of corner from a later version is no reason to lose the theme.
    expect(asTheme({ ...theme, corners: 'wavy' })).toEqual(theme);
    expect(asTheme({ ...theme, corners: 'round' })).toEqual({ ...theme, corners: 'round' });
    for (const menu of ['quiet', 'red', '#111111;x', 5, null]) expect(asTheme({ ...theme, menu })).toEqual(theme);
    for (const menu of ['accent', '#14213a']) expect(asTheme({ ...theme, menu })).toEqual({ ...theme, menu });
    // The list of the account gets all of it, only without the key.
    const whole = { ...theme, corners: 'round', menu: 'accent' } as const;
    expect(withoutKey(asOwnTheme({ key: 'a', ...whole })!)).toEqual(whole);
    for (const broken of [
        null,
        'x',
        [],
        {},
        { ...theme, page: 'red' },
        { ...theme, card: 5 },
        { ...theme, accent: 'url(x)' },
        { ...theme, base: 'blue' },
        { ...theme, cards: 'glass' },
        { ...theme, name: '' },
        { ...theme, name: '"\n[x]' },
    ])
        expect(asTheme(broken)).toBeNull();
});
