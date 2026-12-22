import type { DiskOutlook, ServerDetail, SiteUnit } from '@/types/models';

import { formatDate, formatList, formatNumber, formatPercent, plural, pluralWord } from './format';
import { SLOW_MS, type StatusLook } from './status';

export type ServerTrouble = 'silent' | 'disk' | 'down' | 'alerts' | 'slow' | 'failed' | 'mixed';

export interface ServerAnswer {
    trouble: ServerTrouble | null;
    /** The few words beside the name, the same on every tab. */
    look: StatusLook;
    /** The sentence that starts the overview. */
    sentence: string;
    /** The sites it speaks of. */
    sites: SiteUnit[];
}

type Facts = Pick<ServerDetail, 'name' | 'unreachable_since' | 'open_alerts'>;

const DAY = 86_400;

const isSlow = (site: SiteUnit) =>
    site.status === 'up' && typeof site.response_ms === 'number' && site.response_ms >= SLOW_MS;

const lower = (name: string) => name.replace(/^(Memory|Disk)/, (word) => word.toLowerCase());

/** How a server is, the worst first. Updates that wait never colour it: the server installs them by itself. */
export function serverAnswer(
    server: Facts,
    sites: SiteUnit[],
    disk?: DiskOutlook | null,
    uptimeSeconds?: number | null,
): ServerAnswer {
    const say = (
        trouble: ServerTrouble | null,
        tone: 'ok' | 'warn' | 'bad',
        label: string,
        sentence: string,
        about: SiteUnit[] = [],
    ): ServerAnswer => ({
        trouble,
        look: { label, tone, icon: tone === 'ok' ? 'badge-up' : tone === 'bad' ? 'badge-failed' : 'badge-rolledback' },
        sentence,
        sites: about,
    });

    const down = sites.filter((site) => site.status === 'down');
    const slow = sites.filter(isSlow);
    const failed = sites.filter((site) => site.deploy_failed && site.status !== 'down' && !isSlow(site));
    const alerts = server.open_alerts ?? [];

    if (server.unreachable_since)
        return say('silent', 'bad', 'Does not answer', `${server.name} does not answer`, down);
    if (disk?.almost_full) {
        const sentence = disk.full_at
            ? `The disk is full around ${formatDate(disk.full_at)}`
            : `The disk is ${formatPercent(disk.used_percent)} full`;
        return say('disk', 'bad', 'Disk almost full', sentence, down);
    }
    if (down.length > 0) {
        const all = down.length === sites.length;
        return say(
            'down',
            'bad',
            all && down.length > 1
                ? `All ${plural(down.length, 'site')} are down`
                : `${plural(down.length, 'site')} ${pluralWord(down.length, 'is', 'are')} down`,
            all
                ? down.length === 1
                    ? `${down[0].name} is down`
                    : `All ${plural(down.length, 'site')} are down`
                : `${formatNumber(down.length)} of ${plural(sites.length, 'site')} ${pluralWord(down.length, 'is', 'are')} down`,
            down,
        );
    }
    if (alerts.length > 0) {
        const verb = alerts.length === 1 ? 'needs' : 'need';
        return say(
            'alerts',
            'warn',
            // Beside a name, on a phone too: a list of them is too long there.
            alerts.length === 1
                ? `Works, ${lower(alerts[0])} needs a look`
                : `Works, ${formatNumber(alerts.length)} readings are high`,
            `${formatList(alerts.map((name, i) => (i ? lower(name) : name)))} ${verb} a look`,
        );
    }
    if (slow.length > 0 && failed.length > 0) {
        const words = `${plural(slow.length + failed.length, 'site')} need a look`;
        return say('mixed', 'warn', `Works, ${words}`, words, [...slow, ...failed]);
    }
    if (slow.length > 0) {
        const words = `${plural(slow.length, 'site')} ${pluralWord(slow.length, 'is', 'are')} slow`;
        return say('slow', 'warn', `Works, ${words}`, slow.length === 1 ? `${slow[0].name} is slow` : words, slow);
    }
    if (failed.length > 0) {
        return say(
            'failed',
            'warn',
            `Works, ${plural(failed.length, 'deploy')} failed`,
            failed.length === 1
                ? `The last deploy of ${failed[0].name} failed`
                : `The last deploys of ${plural(failed.length, 'site')} failed`,
            failed,
        );
    }
    if (!disk) return say(null, 'ok', 'Ready', 'Set up, and waiting for its first readings');
    const days = Math.floor((uptimeSeconds ?? 0) / DAY);
    return say(
        null,
        'ok',
        'Works',
        days > 0 ? `Works well, for ${plural(days, 'day')} without a restart` : 'Works well',
    );
}
