import type { SecurityFleetServer, SecurityGroup, SecurityReport, SecurityStanding } from '@/types/security';

import { plural, pluralWord } from './format';
import type { IconName } from './status';

export const securityGroups: Array<{ group: SecurityGroup; label: string; icon: IconName }> = [
    { group: 'sign_in', label: 'Sign-in', icon: 'ssh-key' },
    { group: 'network', label: 'Network', icon: 'firewall' },
    { group: 'updates', label: 'Updates', icon: 'refresh' },
    { group: 'sites', label: 'Sites', icon: 'site' },
    { group: 'data', label: 'Data', icon: 'database' },
];

export const groupLook = (group: SecurityGroup) => securityGroups.find((one) => one.group === group)!;

export const standingWords: Record<SecurityStanding, string> = {
    fine: 'fine',
    look: 'has something to look at',
    accepted: 'accepted',
    not_read: 'could not be read',
    does_not_apply: 'does not apply here',
};

export type SayTone = 'ok' | 'warn' | 'none';

export interface Say {
    tone: SayTone;
    strong: string;
    rest?: string;
}

const checks = (count: number) => plural(count, 'check');
const are = (count: number) => pluralWord(count, 'is', 'are');

/** The one sentence at the top. Nothing is called fine that was not read, or was read too long ago. */
export function saySecurity(report: SecurityReport): Say {
    const { count, unread, detail } = report;
    if (report.agent_needed && !report.looked_at) {
        return { tone: 'none', strong: `This page needs agent ${report.agent_needed} on the server.` };
    }
    if (!report.looked_at) {
        return report.looking
            ? { tone: 'none', strong: 'Sokmo is looking at the server.', rest: 'This takes a few seconds.' }
            : { tone: 'none', strong: 'Not looked at yet.', rest: 'The first look comes within the hour.' };
    }
    if (report.old) {
        return {
            tone: 'warn',
            strong: 'The last look is too old.',
            rest: 'What stands here may have changed since then.',
        };
    }
    const not = unread > 0 ? `${checks(unread)} could not be read.` : '';
    if (!detail) {
        if (count > 0)
            return { tone: 'warn', strong: 'There is something to look at.', rest: 'Ask an owner or admin.' };
        return not ? { tone: 'none', strong: not } : { tone: 'ok', strong: 'Nothing to do.' };
    }
    const fine = detail.checks.filter((check) => check.state === 'fine').length;
    const accepted = detail.checks.filter((check) => check.state === 'accepted').length;
    const kept = accepted > 0 ? `${accepted} ${are(accepted)} accepted.` : '';
    if (count > 0) {
        const others = fine > 0 ? `The other ${kept || not ? '' : `${fine === 1 ? 'check' : checks(fine)} `}` : '';
        const rest = kept || not ? `${checks(fine)} ${are(fine)} fine.` : others && `${others}${are(fine)} fine.`;
        return {
            tone: 'warn',
            strong: `${plural(count, 'thing')} to look at.`,
            rest: [rest, kept, not].filter(Boolean).join(' '),
        };
    }
    if (not) {
        return {
            tone: 'none',
            strong: not,
            rest: [`${checks(fine)} ${are(fine)} fine.`, kept].filter(Boolean).join(' '),
        };
    }
    if (accepted > 0) {
        return {
            tone: 'ok',
            strong: 'Nothing to do.',
            rest: `${checks(fine)} ${are(fine)} fine, and ${accepted} ${are(accepted)} accepted.`,
        };
    }
    return { tone: 'ok', strong: `All ${checks(fine)} are fine.`, rest: 'Nothing to do.' };
}

/** Whether nobody can say that this server is fine. */
export const notKnown = (server: SecurityFleetServer) => !server.looked_at || server.old || server.unread > 0;

export function sayFleet(servers: SecurityFleetServer[]): Say {
    const look = servers.filter((server) => server.count > 0);
    const things = look.reduce((sum, server) => sum + server.count, 0);
    const unknown = servers.filter((server) => server.count === 0 && notKnown(server)).length;
    const missing =
        unknown > 0 ? `${plural(unknown, 'server')} ${pluralWord(unknown, 'has', 'have')} no answer yet.` : '';
    if (look.length > 0) {
        return servers.length > 4
            ? {
                  tone: 'warn',
                  strong: `${look.length} of ${servers.length} servers have something to look at.`,
                  rest: missing,
              }
            : {
                  tone: 'warn',
                  strong: `${plural(things, 'thing')} to look at.`,
                  rest: missing || 'Everything else is fine.',
              };
    }
    if (missing) {
        const fine = servers.length - unknown;
        return { tone: 'none', strong: missing, rest: fine > 0 ? `${plural(fine, 'server')} ${are(fine)} fine.` : '' };
    }
    if (servers.length === 1) return { tone: 'ok', strong: 'The server is fine.', rest: 'Nothing to do.' };
    return { tone: 'ok', strong: `All ${plural(servers.length, 'server')} are fine.`, rest: 'Nothing to do.' };
}

const DAY = 86_400_000;
export type DayState = 'before' | 'since' | 'unknown';

/** The last 14 days, today last: how each was, as far as somebody looked. */
export function lastDays(since: string, watched: string | null, first: boolean, now: number): DayState[] {
    const today = new Date(now).setHours(0, 0, 0, 0);
    const start = new Date(since).getTime();
    const from = watched ? new Date(watched).getTime() : start;
    return Array.from({ length: 14 }, (_, index) => {
        const ends = today - (12 - index) * DAY;
        if (ends > start) return 'since';
        return first || ends <= from ? 'unknown' : 'before';
    });
}

/** The end dates to choose from, in days. The longest is a year. */
export const acceptFor = [
    { days: 30, label: 'A month' },
    { days: 90, label: '3 months' },
    { days: 182, label: 'Half a year' },
    { days: 365, label: 'A year' },
];

export const dayIn = (days: number, now = Date.now()) => new Date(now + days * DAY).toISOString().slice(0, 10);

/** The middle of a name goes first: its end often is what tells servers apart. */
export function nameParts(name: string): [start: string, end: string] {
    // The start of a domain says more than its end.
    if (name.length <= 18 || name.includes('.')) return [name, ''];
    const words = name.split('-');
    const two = words.slice(-2).join('-');
    const end = words.length < 2 ? name.slice(-6) : two.length <= 8 ? two : words[words.length - 1].slice(-10);
    return [name.slice(0, -end.length), end];
}
