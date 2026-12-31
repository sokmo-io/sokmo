import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

import { afterEach, describe, expect, it, vi } from 'vite-plus/test';

import { hasHeading, readPage } from '../../../scripts/guide-pages';
import { guideHref, guides, repoDocs, type GuideName } from './guides';

const names = Object.keys(guides) as GuideName[];

/** The code of the pages, without tests and without the list itself. */
function code(folder: string): string {
    return readdirSync(folder, { withFileTypes: true })
        .map((entry) => {
            const file = join(folder, entry.name);
            if (entry.isDirectory()) return code(file);
            return /\.tsx?$/.test(entry.name) && !/\.test\./.test(entry.name) && entry.name !== 'guides.ts'
                ? readFileSync(file, 'utf8')
                : '';
        })
        .join('\n');
}
const pages = code(join(import.meta.dirname, '..'));

/** The names that really lead to a guide: `guide=…`, `<GuideLink to=…>`, `guide: …`, and a list from a state to one. */
function linked(text: string): Set<string> {
    const places = [
        /\bguide=("[^"]*"|\{[^}]*\})/g,
        /<GuideLink\s[^>]*?\bto=("[^"]*"|\{[^}]*\})/g,
        /\bguide: ('[^']*')/g,
        /\bGuideName>+ = (\{[^}]*\})/g,
    ];
    const found = places.flatMap((place) => [...text.matchAll(place)].map(([, value]) => value));
    return new Set(found.flatMap((value) => [...value.matchAll(/["']([a-z-]+)["']/g)].map(([, name]) => name)));
}
const onPages = linked(pages);

/** How GitHub makes the address of a heading. */
const anchor = (heading: string) =>
    heading
        .toLowerCase()
        .replace(/[^\p{L}\p{N}\s_-]/gu, '')
        .trim()
        .replace(/\s/g, '-');

describe('the addresses of the guides', () => {
    it.each(names)('%s has the form of a guide on the website', (name) => {
        // With the slash the website answers at once. Without it, every visit is sent on first.
        expect(guideHref(name)).toMatch(
            /^https:\/\/sokmo\.io\/docs\/[a-z0-9]+(-[a-z0-9]+)*\/(#[a-z0-9]+(-[a-z0-9]+)*)?$/,
        );
    });

    it('names each address once', () => {
        expect(new Set(names.map(guideHref)).size).toBe(names.length);
    });

    it.each(names)('%s says what it is about, as the end of “Read the guide about”', (name) => {
        const { about } = guides[name];
        expect(about).toMatch(/^[\p{Ll}A]/u);
        expect(about).not.toMatch(/[.…]$/);
    });

    it('says something else for each', () => {
        expect(new Set(names.map((name) => guides[name].about)).size).toBe(names.length);
    });

    it.each(names)('%s is on a page', (name) => {
        expect([...onPages]).toContain(name);
    });

    it('does not take an ordinary word for a link', () => {
        expect([...linked('type Trouble = \'alerts\'; <Icon name="storage" />')]).toEqual([]);
        expect([
            ...linked('<EmptyState guide={manage && \'alerts\'} /><GuideLink className="x" to="storage" />'),
        ]).toEqual(['alerts', 'storage']);
    });

    it('stands in one file: no page writes an address of the docs itself', () => {
        expect(pages.match(/sokmo\.io\/docs|github\.com\/sokmo-io\/sokmo\/blob/g)).toBeNull();
    });
});

describe('the pages in the repository', () => {
    it.each(Object.values(repoDocs))('%s is there, with its heading', (href) => {
        const [, file, heading] =
            /^https:\/\/github\.com\/sokmo-io\/sokmo\/blob\/main\/(docs\/[a-z-]+\.md)(?:#(.+))?$/.exec(href)!;
        const path = join(import.meta.dirname, '../../..', file);
        expect(existsSync(path)).toBe(true);
        if (!heading) return;
        const headings = [...readFileSync(path, 'utf8').matchAll(/^#+ (.+)$/gm)].map(([, text]) => anchor(text));
        expect(headings).toContain(heading);
    });
});

describe('the script that asks the website', () => {
    afterEach(() => vi.unstubAllGlobals());

    it('goes on when a page stops in the middle', async () => {
        const body = new ReadableStream({
            start(stream) {
                stream.enqueue(new TextEncoder().encode('<h1>Backups'));
                stream.error(new Error('stopped in the middle'));
            },
        });
        vi.stubGlobal('fetch', async () => new Response(body));
        expect(await readPage('https://sokmo.io/docs/backups/')).toEqual({ problem: 'stopped in the middle' });
    });

    it('says what else is wrong with a page', async () => {
        vi.stubGlobal('fetch', async () => new Response('', { status: 404 }));
        expect(await readPage('https://sokmo.io/docs/gone/')).toEqual({ problem: 'HTTP 404' });
        vi.stubGlobal('fetch', async () => {
            throw new TypeError('fetch failed', { cause: { code: 'ENOTFOUND' } });
        });
        expect(await readPage('https://sokmo.io/docs/')).toEqual({ problem: 'ENOTFOUND' });
    });

    it('finds a heading by its own id only', () => {
        expect(hasHeading('<h2 class="a" id="connect">', 'connect')).toBe(true);
        expect(hasHeading("<h2 id='connect'>", 'connect')).toBe(true);
        expect(hasHeading('<h2 id=connect>', 'connect')).toBe(true);
        expect(hasHeading('<div data-id="connect">', 'connect')).toBe(false);
        expect(hasHeading('<div title=\'id="connect"\'>', 'connect')).toBe(false);
        expect(hasHeading('<!-- <h2 id="connect"> -->', 'connect')).toBe(false);
        expect(hasHeading('<h2 id="connect-github">', 'connect')).toBe(false);
    });
});

it('the restore table sends a missing database to the same steps as the panel', () => {
    const guide = readFileSync(join(import.meta.dirname, '../../../docs/backups.md'), 'utf8');
    const heading = guideHref('restore-by-hand').split('#')[1];
    const row = guide.split('\n').find((line) => line.startsWith('| The database of this site is not on the server'));
    expect(row).toContain(`](#${heading})`);
    expect([...guide.matchAll(/^## (.+)$/gm)].map(([, title]) => anchor(title))).toContain(heading);
});
