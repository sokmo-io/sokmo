import { expect, it } from 'vite-plus/test';
import { headings, problems } from './check-docs.mjs';

const files = new Set(['README.md', 'docs/README.md', 'docs/backups.md', 'docs/decisions/README.md', 'ops/install.sh']);

/** What is wrong when one page of a repository in order has another text. */
function wrongWith(changed) {
    return problems(
        new Map([
            ['README.md', 'See [the guides](docs/) and `ops/install.sh`.'],
            ['docs/README.md', '[Backups](backups.md#by-hand)'],
            ['docs/backups.md', '# Backups\n\n## By hand\n'],
            ['docs/decisions/README.md', '# Decisions\n'],
            ...Object.entries(changed),
        ]),
        files,
    );
}

it('says nothing when everything is there', () => {
    expect(wrongWith({})).toEqual([]);
});

it('finds a link to a file that is gone', () => {
    expect(wrongWith({ 'README.md': 'One\n[two](docs/old.md)' })).toEqual([
        'README.md:2 links to docs/old.md, which is not there',
    ]);
});

it('finds a link to a heading that has another name now', () => {
    expect(wrongWith({ 'docs/backups.md': '# Backups\n\n## Yourself\n' })).toEqual([
        'docs/README.md:1 links to #by-hand, which docs/backups.md does not have',
    ]);
});

it('finds a file that is only named', () => {
    expect(wrongWith({ 'README.md': 'Run `ops/setup.sh`.' })).toEqual([
        'README.md:1 names ops/setup.sh, which is not there',
    ]);
});

it('finds a page that the list leaves out', () => {
    expect(wrongWith({ 'docs/README.md': '# Documentation' })).toEqual([
        'docs/README.md has no link to docs/backups.md',
    ]);
});

it('leaves examples and other websites alone', () => {
    const page = '```md\n[a](gone.md)\n```\n`[b](gone.md)` [c](https://example.com/gone.md) [d](../../issues)';
    expect(wrongWith({ 'README.md': page })).toEqual([]);
});

it('names headings as GitHub does', () => {
    expect([...headings('# What is `new`?\n## [Two](x.md) words\n## Two words\n```\n# no\n```')]).toEqual([
        'what-is-new',
        'two-words',
        'two-words-1',
    ]);
});
