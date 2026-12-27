// Refuses a file or a function that is too large. What was too large before stands in large-parts.json, and that
// list only gets shorter: node scripts/check-size.mjs --write
// A large part that moves to another file as it is takes its line along by hand.
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import ts from 'typescript';

export const LIMITS = { file: 1000, component: 300, function: 100 };
/** Tests, migrations, and lists of types, which may be long. */
const NOT_MEASURED = /(^|\/)tests(\/|\.rs$)|\.test\.|^database\/|^resources\/js\/types\//;
const LIST = fileURLToPath(new URL('large-parts.json', import.meta.url));

/** The named functions and components at the top of a page file, with their lines. */
export function pageParts(text, file) {
    const source = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true);
    const line = (at) => source.getLineAndCharacterOfPosition(at).line;
    const found = [];
    const add = (name, node) => found.push([name, line(node.end) - line(node.getStart()) + 1]);
    // `memo(function …)` and `forwardRef((…) => …)` too.
    const isPart = (value) => {
        const inner = value && ts.isCallExpression(value) ? value.arguments[0] : value;
        return inner && (ts.isArrowFunction(inner) || ts.isFunctionExpression(inner));
    };
    for (const node of source.statements) {
        if (ts.isFunctionDeclaration(node) && node.body) add(node.name?.text ?? 'default', node);
        if (ts.isExportAssignment(node) && isPart(node.expression)) add('default', node);
        if (!ts.isVariableStatement(node)) continue;
        for (const one of node.declarationList.declarations) if (isPart(one.initializer)) add(one.name.getText(), node);
    }
    return found;
}

/** The functions of a Rust file as rustfmt leaves them: each ends with a brace as far in as it began. */
export function rustParts(text) {
    const lines = text.split('\n');
    const found = [];
    let owner = '';
    lines.forEach((line, from) => {
        const type = /^(?:unsafe )?impl\b.*?(\w+)(?:<[^>]*>)? \{$/.exec(line)?.[1];
        if (type) owner = `${type}::`;
        if (line === '}') owner = '';
        const [, indent, name] = /^(\s*)(?:pub(?:\([^)]*\))? )?(?:const |async |unsafe )*fn (\w+)/.exec(line) ?? [];
        if (!name || line.endsWith('}') || line.endsWith(';')) return;
        const to = lines.findIndex(
            (one, at) => at > from && (one === `${indent}}` || (one.startsWith(`${indent})`) && one.endsWith(';'))),
        );
        found.push([owner + name, to - from + 1]);
    });
    return found;
}

const withoutTests = (text) => text.replaceAll(/^#\[cfg\(test\)\]\nmod \w+ \{\n[^]*?^\}\n/gm, '');

/** What is over its limit in one file: `path` or `path > name`, with its lines. They are
 * rounded up, so that a repair has a little room: a function to ten, a file to a hundred. */
export function largeParts(file, text) {
    const rust = file.endsWith('.rs');
    const code = rust ? withoutTests(text) : text;
    const parts = (rust ? rustParts(code) : pageParts(code, file)).map(([name, lines]) => [
        `${file} > ${name}`,
        lines,
        rust ? LIMITS.function : LIMITS.component,
    ]);
    return [[file, code.trimEnd().split('\n').length, LIMITS.file], ...parts]
        .filter(([, lines, limit]) => lines > limit)
        .map(([part, lines]) => {
            const step = part === file ? 100 : 10;
            return [part, Math.ceil(lines / step) * step];
        });
}

/** What is wrong with the parts of now, next to the list. */
export function problems(now, listed) {
    const grown = Object.entries(now).flatMap(([part, lines]) => {
        if (!(part in listed)) return [`${part} has ${lines} lines. Split it by what it is responsible for.`];
        return lines > listed[part]
            ? [`${part} grew from ${listed[part]} to ${lines} lines. Take something out of it.`]
            : [];
    });
    const shorter = Object.keys(listed).filter((part) => !(part in now) || now[part] < listed[part]);
    return { grown, shorter };
}

function measure() {
    const files = execFileSync('git', ['ls-files', '*.rs', 'resources/js/*.ts', 'resources/js/*.tsx'], {
        encoding: 'utf8',
    });
    const wanted = files.split('\n').filter((file) => file && !NOT_MEASURED.test(file));
    const parts = wanted.flatMap((file) => largeParts(file, fs.readFileSync(file, 'utf8')));
    // A method that two traits give one type counts as the longer one.
    return parts.reduce((all, [part, lines]) => ({ ...all, [part]: Math.max(lines, all[part] ?? 0) }), {});
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
    const now = measure();
    const listed = JSON.parse(fs.readFileSync(LIST, 'utf8'));
    const { grown, shorter } = problems(now, listed);
    if (process.argv.includes('--write') && grown.length === 0) {
        const sorted = Object.fromEntries(
            Object.keys(now)
                .toSorted()
                .map((part) => [part, now[part]]),
        );
        fs.writeFileSync(LIST, `${JSON.stringify(sorted, null, 4)}\n`);
        console.log(`${Object.keys(now).length} large parts are on the list.`);
    } else if (grown.length + shorter.length > 0) {
        grown.forEach((one) => console.error(one));
        shorter.forEach((part) => console.error(`${part} got shorter. Run: node scripts/check-size.mjs --write`));
        process.exitCode = 1;
    } else {
        console.log(`Nothing is over its limit. ${Object.keys(now).length} large parts are left to split.`);
    }
}
