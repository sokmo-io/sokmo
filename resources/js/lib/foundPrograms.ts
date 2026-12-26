import { partName } from '@/components/icons/Chips';
import type { FoundProgram } from '@/types/models';

const names: Record<string, string> = { apache2: 'Apache', 'docker-proxy': 'Docker', unknown: 'A program' };
const known = new Set(['nginx', 'caddy', 'mysql', 'mariadb', 'postgresql']);

/** What people call it. The server names other programs as Linux does. */
export const foundName = ({ name }: Pick<FoundProgram, 'name'>) =>
    known.has(name) ? partName(name) : (names[name] ?? name);

export const portsOf = (ports: number[]) => {
    const all = [...ports].sort((a, b) => a - b);
    if (all.length < 2) return `port ${all[0]}`;
    if (all.length > 4) return `${all.length} ports`;
    return `the ports ${all.slice(0, -1).join(', ')} and ${all.at(-1)}`;
};

/** What a setup does to it, in one or two short sentences. */
export function whatHappens(program: FoundProgram): string {
    const { effect, kind, ports, blocks = [], name } = program;
    if (effect === 'stays') return 'Keeps running. Only this server reaches it, as now.';
    if (effect === 'replaced') {
        const file = name === 'caddy' ? 'Caddyfile' : `${name}.conf`;
        return `Its sites stop. Sokmo writes its own settings, and keeps yours as ${file}.before-sokmo.`;
    }
    if (effect === 'in_the_way') {
        if (name === 'postgresql') return 'Sokmo does not take over a database, so this server cannot be set up.';
        const web = blocks.filter((port) => port !== 5432);
        const has = [
            web.length > 0 && `${portsOf(web)}, which the web server of Sokmo needs`,
            blocks.includes(5432) && 'port 5432, which PostgreSQL needs',
        ];
        return `It has ${has.filter(Boolean).join(', and ')}.`;
    }
    return kind === 'web'
        ? `Keeps running, but its sites go offline: the new firewall closes ${portsOf(ports)}.`
        : `Keeps running. The new firewall closes ${portsOf(ports)}, so only this server reaches it.`;
}

/** Something that people use now would stop, so another server is the better answer. */
export const wouldStop = (programs: FoundProgram[]) =>
    programs.some(({ effect, kind }) => effect === 'replaced' || (effect === 'closed' && kind !== 'database'));

export const inTheWay = (programs: FoundProgram[] = []) => programs.some(({ effect }) => effect === 'in_the_way');

export function foundTitle(programs: FoundProgram[]): string {
    const [first, ...others] = programs;
    if (!first) return '';
    if (others.length === 0) return `${foundName(first)} ${first.running ? 'runs' : 'is'} here already`;
    if (others.length === 1) return `${foundName(first)} and ${foundName(others[0])} run here already`;
    return `${programs.length} programs run here already`;
}
