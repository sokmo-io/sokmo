/*
 * Looks for documentation that no longer fits the repository:
 *
 *   node scripts/check-docs.mjs
 *
 * It finds links to a file or a heading that is not there, files that a guide names and nobody can find, and pages
 * that the lists in docs/README.md and docs/decisions/README.md leave out. Whether a sentence is still true only a
 * person can say.
 */
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { dirname, normalize } from 'node:path';
import { fileURLToPath } from 'node:url';

/** The text without its blocks of code, line by line. A link or a heading in an example is none. */
function outsideCode(text) {
    let code = false;
    return text.split('\n').map((line) => {
        const fence = /^\s*(```|~~~)/.test(line);
        if (fence) code = !code;
        return fence || code ? '' : line;
    });
}

/** The names that GitHub gives to the headings of a page. */
export function headings(text) {
    const seen = new Map();
    const names = new Set();
    for (const line of outsideCode(text)) {
        const title = /^#{1,6}\s+(.*)$/.exec(line)?.[1];
        if (title === undefined) continue;
        const words = title
            .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
            .trim()
            .toLowerCase();
        const name = words.replace(/[^\p{L}\p{N}\p{M}_\- ]/gu, '').replaceAll(' ', '-');
        const before = seen.get(name) ?? 0;
        seen.set(name, before + 1);
        names.add(before ? `${name}-${before}` : name);
    }
    for (const [, id] of text.matchAll(/<a (?:id|name)="([^"]+)"/g)) names.add(id);
    return names;
}

/** Links of a page to this repository, each with its line. */
function links(text) {
    return outsideCode(text).flatMap((line, at) =>
        [...line.replace(/`[^`]*`/g, '').matchAll(/\]\(([^)\s]+)(?:\s+"[^"]*")?\)/g)]
            .map(([, href]) => ({ href, line: at + 1 }))
            .filter(({ href }) => !/^(?:[a-z]+:|\/\/)/i.test(href)),
    );
}

/** Files of this repository that a page names in `code`, without a pattern or a line number. */
function named(text) {
    return outsideCode(text).flatMap((line, at) =>
        // The framework brings documentation of its own.
        (line.includes('laravel-rust')
            ? []
            : [...line.matchAll(/`((?:docs|ops|scripts|crates)\/[\w./-]+\.(?:md|sh|mjs|rs|yml|json))`/g)]
        ).map(([, file]) => ({
            file,
            line: at + 1,
        })),
    );
}

/** What is wrong in `pages` (path to text). `files` are all files of the repository. */
export function problems(pages, files) {
    const folders = new Set();
    for (const file of files) {
        for (let folder = dirname(file); folder !== '.'; folder = dirname(folder)) folders.add(folder);
    }
    const known = (path) => files.has(path) || folders.has(path.replace(/\/$/, '')) || path === '.' || path === './';
    const found = [];

    for (const [page, text] of pages) {
        for (const { href, line } of links(text)) {
            const [path, heading] = decodeURIComponent(href).split('#');
            const target = path ? normalize(`${dirname(page)}/${path}`) : page;
            // A link out of the repository, such as ../../issues, leads to a page of GitHub.
            if (target.startsWith('..')) continue;
            if (!known(target)) found.push(`${page}:${line} links to ${target}, which is not there`);
            else if (heading && pages.has(target) && !headings(pages.get(target)).has(heading)) {
                found.push(`${page}:${line} links to #${heading}, which ${target} does not have`);
            }
        }
        for (const { file, line } of named(text)) {
            if (!known(file)) found.push(`${page}:${line} names ${file}, which is not there`);
        }
    }

    for (const folder of ['docs', 'docs/decisions']) {
        const list = `${folder}/README.md`;
        const listed = new Set(
            links(pages.get(list) ?? '').map(({ href }) => normalize(`${folder}/${href.split('#')[0]}`)),
        );
        for (const page of pages.keys()) {
            if (dirname(page) === folder && page !== list && !listed.has(page)) {
                found.push(`${list} has no link to ${page}`);
            }
        }
    }
    return found;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
    const root = fileURLToPath(new URL('..', import.meta.url));
    const files = new Set(
        execFileSync('git', ['ls-files', '-z'], { cwd: root, encoding: 'utf8' }).split('\0').filter(Boolean),
    );
    // Parts of others, and the changelog, which names files of its time.
    const ours = [...files].filter(
        (file) => file.endsWith('.md') && !/^(?:vendor|\.agents)\//.test(file) && file !== 'CHANGELOG.md',
    );
    const wrong = problems(new Map(ours.map((file) => [file, readFileSync(`${root}/${file}`, 'utf8')])), files);
    for (const line of wrong) console.log(line);
    console.log(wrong.length ? `${wrong.length} to repair.` : `${ours.length} pages fit the repository.`);
    process.exitCode = wrong.length ? 1 : 0;
}
