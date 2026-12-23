import { expect, it } from 'vite-plus/test';

import { buildFileFor, newFileOnGitHub, yamlTokens, type BuildFile } from './buildFile';
import type { Runtime } from '@/types/models';

/** What the panel writes for every kind of app: `tests/deploys/build_files.rs` keeps these. */
const golden = Object.entries(
    import.meta.glob<string>('../../../tests/fixtures/build-files/*.yml', {
        query: '?raw',
        import: 'default',
        eager: true,
    }),
).map(([path, text]) => ({ name: path.split('/').at(-1)!, text }));
const file = (name: string): BuildFile[] => [
    { runtime: name.split('-')[0] as Runtime, text: golden.find((one) => one.name === `${name}.yml`)!.text },
];

it('puts what the form says in the file, and nothing that would break it', () => {
    const go = { runtime: 'go' as const, binary_name: 'web' };
    expect(buildFileFor(file('go-yarn'), go)).toContain("BINARY_NAME: 'web'\n");
    expect(buildFileFor(file('go-yarn'), { ...go, binary_name: 'a\nb' })).toBe('');
    const php = { runtime: 'php' as const, binary_name: '', php_version: '8.3' };
    expect(buildFileFor(file('php-npm'), php)).toContain("PHP_VERSION: '8.3'\n");
    expect(buildFileFor(file('php-npm'), { ...php, php_version: null })).toBe('');
    // The panel has no file for this language, or none at all.
    expect(buildFileFor(file('go-yarn'), php)).toBe('');
    expect(buildFileFor(undefined, go)).toBe('');
});

it('opens GitHub with every file filled in, and without a text that is too long', () => {
    expect(golden.length).toBeGreaterThan(8);
    for (const { name, text } of golden) {
        const { href, filled } = newFileOnGitHub('acme/customer-support-portal', 'release/web', text);
        expect(filled, name).toBe(true);
        const url = new URL(href);
        expect(url.pathname).toBe('/acme/customer-support-portal/new/release/web');
        expect(url.searchParams.get('filename')).toBe('.github/workflows/sokmo.yml');
        expect(url.searchParams.get('value')).toBe(text);
    }
    const long = newFileOnGitHub('acme/shop', 'main', '# comment\n'.repeat(700));
    expect(long).toEqual({
        href: 'https://github.com/acme/shop/new/main?filename=.github%2Fworkflows%2Fsokmo.yml',
        filled: false,
    });
});

it('colours a line without losing a letter of it', () => {
    for (const { text } of golden) {
        for (const line of text.split('\n')) {
            expect(
                yamlTokens(line)
                    .map((token) => token.text)
                    .join(''),
            ).toBe(line);
        }
    }
    const tones = (line: string) => yamlTokens(line).map(({ text, tone }) => [text, tone?.replace('text-', '')]);
    expect(tones("    - uses: 'a'")).toEqual([
        ['    ', undefined],
        ['- ', 'code-muted'],
        ['uses', 'info-fg'],
        [': ', undefined],
        ["'a'", 'success-fg'],
    ]);
    expect(tones('  # name: x')[1]).toEqual(['# name: x', 'code-muted']);
    expect(tones('name: sokmo-${{ github.sha }}').at(-1)).toEqual(['${{ github.sha }}', 'done-fg']);
});
