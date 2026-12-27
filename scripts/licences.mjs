/*
 * Writes one text file with the licence of every part of a release: each crate, and for the panel
 * also each npm package of its pages.
 *
 *   node scripts/licences.mjs panel licences.txt
 *   node scripts/licences.mjs agent licences.txt
 *
 * It stops when a part has no licence text, or a licence that is not in about.toml or below.
 * Needs cargo-about 0.9.3 (`cargo install --locked --version =0.9.3 --features cli cargo-about`),
 * and for the panel the installed npm packages (`npm ci`).
 */
import { execFileSync } from 'node:child_process';
import { readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';

const root = join(import.meta.dirname, '..');
const [what, out] = process.argv.slice(2);
const folder = { panel: '.', agent: 'crates/sokmo-agent' }[what];
if (!folder || !out) {
    console.error('Usage: node scripts/licences.mjs panel|agent <file>');
    process.exit(1);
}

/** What an npm package of the pages may have. The fonts use OFL-1.1. */
const NPM = ['MIT', 'ISC', 'Apache-2.0', 'BSD-2-Clause', 'BSD-3-Clause', '0BSD', 'OFL-1.1'];

const run = (command, args) =>
    execFileSync(command, args, {
        cwd: root,
        encoding: 'utf8',
        maxBuffer: 1 << 28,
        stdio: ['ignore', 'pipe', 'inherit'],
    });

/** The files of a folder that say who made the part and what is allowed. */
const notices = (path, names) =>
    readdirSync(path, { withFileTypes: true })
        .filter((file) => file.isFile() && names.test(file.name))
        .map((file) => readFileSync(join(path, file.name), 'utf8'));

/** Text -> the parts that share it, so the same text stands in the file once. */
const texts = new Map();
const add = (licence, text, part) => {
    const key = text.replace(/\r/g, '').trim();
    if (!texts.has(key)) texts.set(key, { licence, parts: new Set() });
    texts.get(key).parts.add(part);
};

const about = ['about', 'generate', '--locked', '--fail', '--format', 'json', '--config', join(root, 'about.toml')];
const { licenses } = JSON.parse(run('cargo', [...about, '--manifest-path', join(root, folder, 'Cargo.toml')]));
for (const { id, text, source_path: found, used_by: users } of licenses) {
    // The crates of this repository have no source. Those in vendor/ are from others, with a change of ours.
    const changed = (crate) => dirname(dirname(crate.manifest_path)) === join(root, 'vendor');
    for (const { crate } of users.filter((user) => user.crate.source || changed(user.crate))) {
        const name = `${crate.name} ${crate.version}${changed(crate) ? ', changed by Sokmo' : ''}`;
        // Without a file of its own, a crate gets the standard text, which names nobody.
        const people = crate.authors?.map((author) => author.replace(/\s*<.*>/, '')).join(', ');
        const authors = people || crate.repository || 'see crates.io';
        add(id, text, found ? name : `${name}, by ${authors}`);
        for (const notice of notices(dirname(crate.manifest_path), /^(notice|copyright|authors)/i)) {
            add('Notice', notice, name);
        }
    }
}

if (what === 'panel') {
    const list = ['ls', '--omit=dev', '--omit=optional', '--all', '--parseable'];
    const paths = run('npm', list).trim().split('\n').slice(1);
    const wrong = [];
    for (const path of new Set(paths)) {
        const { name, version, license } = JSON.parse(readFileSync(join(path, 'package.json'), 'utf8'));
        const found = notices(path, /^(licen[cs]e|copying|notice)/i);
        if (!NPM.includes(license)) wrong.push(`${name} ${version} has the licence ${license}`);
        if (!found.length) wrong.push(`${name} ${version} has no licence text`);
        for (const text of found) add(license, text, `${name} ${version} (npm)`);
    }
    if (wrong.length) {
        console.error(wrong.join('\n'));
        process.exit(1);
    }
    add('Brand marks', readFileSync(join(root, 'THIRD-PARTY-NOTICES'), 'utf8'), 'Logos in the pages');
}

const line = '='.repeat(80);
const byName = (a, b) => a.localeCompare(b, 'en');
const sections = [...texts]
    .map(([text, { licence, parts }]) => ({ text, licence, parts: [...parts].sort(byName) }))
    .sort((a, b) => byName(a.licence, b.licence) || byName(a.parts[0], b.parts[0]))
    .map(
        ({ text, licence, parts }) =>
            `${line}\n${licence}\n${parts.map((part) => `  ${part}`).join('\n')}\n\n${text}\n`,
    );
const intro = `Sokmo contains the parts below. Thank you to everybody who made them.
Each text follows the names of the parts that use it.
The source of each crate is on https://crates.io, the source of each npm package on https://www.npmjs.com.
Sokmo uses them unchanged, except those with "changed by Sokmo". The source of these, with a list of the changes, is in
the folder vendor of https://github.com/sokmo-io/sokmo.
`;
writeFileSync(out, `${intro}\n${sections.join('\n')}`);
console.log(
    `${new Set([...texts.values()].flatMap(({ parts }) => [...parts])).size} parts, ${sections.length} texts in ${out}`,
);
