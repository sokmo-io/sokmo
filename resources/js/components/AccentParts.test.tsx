// @vitest-environment happy-dom
import { readFileSync } from 'node:fs';
import { createRef, type ReactNode } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vite-plus/test';

import { Checkbox } from '@/components/Checkbox';
import { CodeInput, EMPTY_CODE } from '@/components/CodeInput';
import { Amount } from '@/components/php/Rows';
import { Switch as SettingSwitch } from '@/components/SiteSettingsFields';
import { Switch } from '@/components/Switch';
import { phpNumbers } from '@/lib/phpValues';
import { contrast, derive, isHex, MARK, readyTheme } from '@/lib/theme';

/*
 * What lies on the accent, and the ring in it, with accents that somebody can pick by accident. The classes
 * lead to the token in app.css and from there to the colour that lib/theme.ts works out.
 */
const css = readFileSync('resources/css/app.css', 'utf8');
const themes = (['dark', 'light'] as const).flatMap((base) =>
    ['#ffffff', '#000000', '#808080', '#ffff00'].map((accent) => ({ ...readyTheme(base), accent })),
);

function markup(part: ReactNode): HTMLElement {
    const box = document.createElement('div');
    box.innerHTML = renderToStaticMarkup(part);
    return box;
}
/** The colour of `bg-mark`, `outline-ring` or `var(--color-ring)` in this theme. */
function colour(name: string, set: Record<string, string>): string {
    const value = new RegExp(`--color-${name}:\\s*([^;]+);`).exec(css)![1];
    return set[/^var\((.+)\)$/.exec(value)?.[1] ?? ''] ?? value;
}
/** An <svg> has no plain className. */
const classes = (from: Element) => from.getAttribute('class') ?? '';
const found = (from: Element, pattern: RegExp) => {
    const name = pattern.exec(classes(from))?.[1];
    expect(name, `${pattern} in ${classes(from)}`).toBeTruthy();
    return name!;
};

it('breaks a long domain in the text of a switch', () => {
    const setting = markup(<SettingSwitch label="x" description="y" checked onChange={() => {}} />);
    expect(setting.querySelector('[id$="-desc"]')!.classList).toContain('[overflow-wrap:anywhere]');
});

describe('on the accent', () => {
    const setting = markup(<SettingSwitch label="x" description="y" checked onChange={() => {}} />);
    const plain = markup(<Switch checked onCheckedChange={() => {}} />);
    const box = markup(<Checkbox checked onCheckedChange={() => {}} />);
    it.each([
        [
            'the thumb of a switch with a label',
            setting.querySelector('button')!,
            /(?:^| )bg-(\S+)/,
            setting.querySelector('button > span')!,
            /(?:^| )bg-(\S+)/,
        ],
        [
            'the thumb of a switch',
            plain.querySelector('input')!,
            / checked:bg-(\S+)/,
            plain.querySelector('i')!,
            /peer-checked:bg-(\S+)/,
        ],
        [
            'the tick in a box',
            box.querySelector('input')!,
            /(?:^| )checked:bg-(\S+)/,
            box.querySelector('svg')!,
            /(?:^| )text-(canvas|white|fg\S*)/,
        ],
    ])('%s can be seen', (_, under, fill, on, mark) => {
        for (const theme of themes) {
            const { set } = derive(theme);
            const ratio = contrast(colour(found(on, mark), set), colour(found(under, fill), set));
            expect(ratio, `${theme.base} ${theme.accent}`).toBeGreaterThanOrEqual(MARK);
        }
    });
});

describe('the ring of a field', () => {
    const code = markup(
        <CodeInput digits={EMPTY_CODE} onDigits={() => {}} onComplete={() => {}} inputs={createRef() as never} />,
    );
    const amount = markup(<Amount about={phpNumbers.memory} value={64} limits={[16, 512]} onChange={() => {}} />);
    it.each([
        ['a box of a code', code.querySelector('input')!, /focus(?:-visible)?:outline-(ring|accent\S*)/],
        [
            'a number with less and more',
            amount.firstElementChild!,
            /has-\[input:focus-visible\]:shadow-\[0_0_0_1px_var\(--color-(ring)\)\]/,
        ],
    ])('is solid around %s', (_, field, ring) => {
        for (const theme of themes) {
            const { set } = derive(theme);
            const shown = colour(found(field, ring), set);
            expect(isHex(shown), shown).toBe(true);
            for (const ground of ['--s-panel', '--s-overlay'])
                expect(contrast(shown, set[ground]), `${theme.base} ${theme.accent}`).toBeGreaterThanOrEqual(MARK);
        }
    });
});
