import { expect, it } from 'vite-plus/test';

import { asOwnTheme, newKey, readyThemes, withOldKey, type Theme } from './theme';
import { isThemeName } from './theme';
import { freeName, nameProblem, readTheme, readThemeFile, themeFileName, themeText } from './themeFile';

const themes: Theme[] = readyThemes.map(({ name, base, page, card, accent, cards }) => ({
    name,
    base,
    page,
    card,
    accent,
    cards,
}));
const harbour = themes.find((theme) => theme.name === 'Harbour')!;
const file = (content: string | Uint8Array<ArrayBuffer>, name = 'theme.toml') => new File([content], name);

it.each(themes)('reads $name again from its file, and says the format on top', async (theme) => {
    const text = themeText(theme);
    expect(text.split('\n')[0]).toBe('# Sokmo theme, format 1');
    expect(await readThemeFile(file(text))).toEqual({ theme, left: [], newer: false });
});

it.each([
    ['Harbour', 'harbour.toml'],
    ['Zoë’s plum', 'zoes-plum.toml'],
    ['a'.repeat(40), `${'a'.repeat(40)}.toml`],
    ["(+) & '._-", 'theme.toml'],
    ['茶', 'theme.toml'],
    ['../../etc/passwd', 'etc-passwd.toml'],
    ['Con', 'con-theme.toml'],
])('makes the name “%s” safe for a file', (name, safe) => {
    expect(themeFileName(name)).toBe(safe);
});

it('gives a name that is taken the next number, within 40 characters', () => {
    expect(freeName('Harbour', [])).toBe('Harbour');
    expect(freeName('harbour', ['Harbour'])).toBe('harbour 2');
    expect(freeName('Harbour 2', ['Harbour', 'Harbour 2'])).toBe('Harbour 3');
    const long = 'a'.repeat(40);
    expect(freeName(long, [long])).toBe(`${'a'.repeat(38)} 2`);
    // A letter of two units is whole or not there. The server counts letters too.
    const wide = `${'a'.repeat(37)}𐐀bc`;
    expect(freeName(wide, [wide])).toBe(`${'a'.repeat(37)}𐐀 2`);
    const all = '𐐀'.repeat(40);
    expect(freeName(all, [all])).toBe(`${'𐐀'.repeat(38)} 2`);
    expect(isThemeName(freeName(all, [all]))).toBe(true);
    // Never a name that nobody could save.
    expect(freeName('<b>', ['<b>', 'My theme'])).toBe('My theme 2');
    expect(nameProblem('Harbour', ['harbour'])).toBe('You have another theme with this name.');
    expect(nameProblem('<b>', [])).toBe('Use 1 to 40 letters, numbers and spaces.');
    expect(nameProblem('Harbour', ['Paper'])).toBeUndefined();
});

it.each([
    ['an empty file', '', 'there is nothing in it'],
    ['another text', 'Dear all,\nsee you on Monday.', 'it has no colours of a theme'],
    ['a sign that cannot be seen', `${themeText(harbour)}\0`, 'it is not a text file'],
    ['a terminal code', themeText(harbour).replace('Harbour', '\x1b[31mHarbour'), 'it is not a text file'],
    ['a picture', new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0xff, 0xd8]), 'it is not a text file'],
    ['a file above the limit', themeText(harbour) + '#'.repeat(16 * 1024), 'it is larger than 16 KB'],
])('says in one sentence why %s is no theme', async (_, content, why) => {
    expect(await readThemeFile(file(content))).toMatchObject({ theme: null, why });
});

it('does not read a file above the limit at all', async () => {
    const large = file('x'.repeat(16 * 1024 + 1));
    large.arrayBuffer = () => Promise.reject(new Error('it was read'));
    expect(await readThemeFile(large)).toMatchObject({ theme: null, why: 'it is larger than 16 KB' });
});

it('names the wrong line', () => {
    const read = readTheme(themeText({ ...harbour, card: 'url(https://example.com)' }));
    expect(read).toMatchObject({ theme: null, why: 'one thing in it is wrong', lines: [{ line: 7 }] });
});

it('opens a file from a later version and names what it left out', () => {
    const read = readTheme(
        themeText(harbour).replace('format 1', 'format 2').replace('[cards]', '[cards]\nglow = "9"'),
    );
    expect(read).toMatchObject({ theme: harbour, newer: true, left: [{ message: 'Sokmo does not know “glow”.' }] });
});

it('takes a key only as the server does', () => {
    const own = withOldKey(harbour);
    expect(asOwnTheme(own)).toEqual(own);
    expect(asOwnTheme({ ...own, key: newKey() })).not.toBeNull();
    for (const key of ['', 'A', 'a b', 'a'.repeat(37), 5, undefined]) expect(asOwnTheme({ ...own, key })).toBeNull();
});
