// The list of what is over a limit today: `lines` for what is long, `ways` for what has too many ways through it.
// It only gets shorter.
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';

const LIST = fileURLToPath(new URL('large-parts.json', import.meta.url));

/** What is wrong with the parts of now, next to the list. `unit` is what is counted, `advice` what helps. */
export function problems(now, listed, { unit, advice }) {
    const grown = Object.entries(now).flatMap(([part, count]) => {
        if (!(part in listed)) return [`${part} has ${count} ${unit}, rounded up. ${advice}`];
        return count > listed[part]
            ? [`${part} grew from ${listed[part]} to ${count} ${unit}, rounded up. ${advice}`]
            : [];
    });
    const shorter = Object.keys(listed).filter((part) => !(part in now) || now[part] < listed[part]);
    return { grown, shorter };
}

/** The parts by name. Two in one file can share a name, such as a method that two traits give one type: the second
 * one gets a number, so that it cannot hide behind the first. */
export function byName(parts) {
    const seen = {};
    return Object.fromEntries(
        parts.map(([part, count]) => {
            seen[part] = (seen[part] ?? 0) + 1;
            return [seen[part] === 1 ? part : `${part} (${seen[part]})`, count];
        }),
    );
}

/** Compares one measure with its part of the list, and says how it went. `--write` takes out what got shorter.
 * `measured` tells which files this run looked at, so that the others stay as they are. */
export function compare(measure, now, { unit, advice, measured = () => true }) {
    const list = JSON.parse(fs.readFileSync(LIST, 'utf8'));
    const entries = Object.entries(list[measure]);
    const listed = Object.fromEntries(entries.filter(([part]) => measured(part)));
    const { grown, shorter } = problems(now, listed, { unit, advice });
    const left = Object.keys(now).length;
    if (process.argv.includes('--write') && grown.length === 0) {
        const others = Object.fromEntries(entries.filter(([part]) => !measured(part)));
        const all = Object.entries({ ...others, ...now }).toSorted(([a], [b]) => (a < b ? -1 : 1));
        fs.writeFileSync(LIST, `${JSON.stringify({ ...list, [measure]: Object.fromEntries(all) }, null, 4)}\n`);
        console.log(`${left} parts are on the list.`);
    } else if (grown.length + shorter.length > 0) {
        const command = process.argv.slice(2).filter((word) => word !== '--write');
        const script = `node scripts/${process.argv[1].split('/').at(-1)}`;
        grown.forEach((one) => console.error(one));
        shorter.forEach((part) => console.error(`${part} got better. Run: ${[script, ...command].join(' ')} --write`));
        process.exitCode = 1;
    } else {
        console.log(`Nothing is over its limit. ${left} parts of the list are left to split.`);
    }
}
