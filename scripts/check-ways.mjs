// Refuses a function with too many ways through it. What was over the limit before stands in large-parts.json, and
// that list only gets shorter: node scripts/check-ways.mjs pages|rust --write
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { compare, byName } from './large-parts.mjs';

/** Rounded up, so that a repair has a little room. */
const room = (ways) => Math.ceil(ways / 5) * 5;

/** The functions over the limit of oxlint, which is 20, from its report. */
export function pageWays(report) {
    const parts = JSON.parse(report)
        .diagnostics.toSorted((a, b) => a.labels[0].span.line - b.labels[0].span.line)
        .map(({ filename, message }) => {
            const name = /`([^`]+)`/.exec(message)?.[1] ?? '(without a name)';
            return [`${filename} > ${name}`, room(Number(/complexity of (\d+)/.exec(message)[1]))];
        });
    return byName(parts);
}

/** The functions over the limit of Clippy, which is 25, from the messages of Cargo: one JSON object in a line. */
export function rustWays(report) {
    const parts = report
        .split('\n')
        .filter((line) => line.includes('clippy::cognitive_complexity'))
        .map((line) => JSON.parse(line).message)
        .filter((message) => message?.code?.code === 'clippy::cognitive_complexity')
        .toSorted((a, b) => a.spans[0].line_start - b.spans[0].line_start)
        .map(({ message, spans: [span] }) => {
            const name = /\bfn (\w+)/.exec(span.text.map(({ text }) => text).join(' '))?.[1] ?? '(without a name)';
            return [`${span.file_name} > ${name}`, room(Number(/\((\d+)\/\d+\)/.exec(message)[1]))];
        });
    return byName(parts);
}

const LANGUAGES = {
    pages: {
        read: pageWays,
        command: ['node_modules/.bin/oxlint', '-A', 'all', '-W', 'complexity', '--format', 'json', 'resources/js'],
        measured: (part) => part.startsWith('resources/'),
    },
    rust: {
        read: rustWays,
        // Everything else that Clippy finds has its own step, with every target.
        command: [
            'cargo',
            'clippy',
            '--workspace',
            '--locked',
            '--message-format',
            'json',
            '--',
            '-A',
            'clippy::all',
            '-W',
            'clippy::cognitive_complexity',
        ],
        measured: (part) => !part.startsWith('resources/'),
    },
};

if (process.argv[1] === fileURLToPath(import.meta.url)) {
    const language = LANGUAGES[process.argv[2]];
    if (!language) throw new Error('Say which ones: node scripts/check-ways.mjs pages|rust');
    const [program, ...words] = language.command;
    const { status, stdout, error } = spawnSync(program, words, {
        encoding: 'utf8',
        maxBuffer: 1024 ** 3,
        stdio: ['ignore', 'pipe', 'inherit'],
    });
    // Without this a tool that did not run looks like code without a fault.
    if (status !== 0) throw new Error(`${program} did not finish.`, { cause: error });
    compare('ways', language.read(stdout), {
        unit: 'ways through it',
        advice: 'Move its decisions into small functions with a name, or its cases into a table.',
        measured: language.measured,
    });
}
