/* What a server installed by itself, in words. */

import { plural } from '@/lib/format';
import type { ServerInstall } from '@/types/models';

const LOGOS = new Set(['nginx', 'caddy', 'php', 'postgresql', 'mysql', 'mariadb', 'redis']);

export const stoppedCount = (one: ServerInstall) => one.stopped.length + one.more_stopped;

/** "PHP 8.4.28 → 8.4.29": the 8.4 of the name is in its version already. */
function step({ name, from, to }: ServerInstall['programs'][number]): string {
    const space = name.lastIndexOf(' ');
    const repeats = space > 0 && `${from}.`.startsWith(`${name.slice(space + 1)}.`);
    return `${repeats ? name.slice(0, space) : name} ${from} → ${to}`;
}

/** "Nginx 1.30.1 → 1.30.2 and 3 more", or that the server started again. */
export function installedTitle(one: ServerInstall): string {
    const [first] = one.programs;
    const more = one.programs.length - 1 + one.more_programs;
    const what = first && `${step(first)}${more > 0 ? ` and ${more} more` : ''}`;
    if (!one.restarted) return what ?? 'Packages';
    return what ? `The server started again, with ${what}` : 'The server started again';
}

/** The program whose logo stands for the entry, as `PartMark` knows it. Not every program has one. */
export function logoOf(one: ServerInstall): string | null {
    const name = one.restarted ? undefined : one.programs[0]?.name;
    const part = name?.replace(/ [\d.]+$/, '').toLowerCase();
    if (part === 'linux kernel') return 'ubuntu';
    return part && LOGOS.has(part) ? part : null;
}

/** How the sites took it, and `short` for a phone. Null when there was no site to ask and every service runs. */
export function answered(one: ServerInstall): { bad: boolean; text: string; short: string } | null {
    const stopped = stoppedCount(one);
    if (stopped > 0) {
        if (one.unchecked) {
            return { bad: true, text: `${plural(stopped, 'site')} stopped answering`, short: `${stopped} stopped` };
        }
        const sites = Math.max(one.sites, stopped);
        if (sites === 1) return { bad: true, text: 'Its site stopped answering', short: 'Its site stopped' };
        const who = stopped === sites ? `All ${sites}` : `${stopped} of ${sites}`;
        return { bad: true, text: `${who} sites stopped answering`, short: `${who} stopped` };
    }
    if (one.services.length > 0) {
        const who = plural(one.services.length, 'service');
        return { bad: true, text: `${who} did not come back`, short: `${who} down` };
    }
    if (one.sites === 0) return null;
    if (one.unchecked) {
        return { bad: false, text: `${plural(one.sites, 'site')} answered`, short: `${one.sites} answered` };
    }
    if (one.sites === 1) return { bad: false, text: 'Its site answered', short: 'Its site answered' };
    return { bad: false, text: `All ${one.sites} sites answered`, short: `All ${one.sites} answered` };
}
