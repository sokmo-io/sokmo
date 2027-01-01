import { stoppedOn } from '@/lib/databasePrograms';
import { formatDiskUse, formatLatency, formatNumber, formatPercent, plural, pluralWord } from '@/lib/format';
import { answered, SILENT_AFTER } from '@/lib/health';
import { setupLabels } from '@/lib/status';
import type {
    MapServer,
    OverviewMap,
    OverviewSiteState,
    OverviewSummary,
    OverviewTrouble,
    SiteStates,
} from '@/types/pages';

/** The worst first, as the bar and the marks have them. */
export const siteStates: OverviewSiteState[] = ['down', 'slow', 'deploying', 'unchecked', 'waiting', 'up'];

export const totalOf = (states: SiteStates) => siteStates.reduce((sum, state) => sum + states[state], 0);

export const isSilent = ({ last_check_seconds: seconds }: OverviewSummary) =>
    seconds !== undefined && seconds > SILENT_AFTER;

function serverTrouble({ servers }: OverviewSummary, troubles: OverviewTrouble[]): string | null {
    if (servers.unreachable > 0) {
        const line = troubles.find((trouble) => trouble.kind === 'unreachable');
        return servers.unreachable === 1 && line
            ? `${line.server_name} does not answer`
            : `${plural(servers.unreachable, 'server')} ${pluralWord(servers.unreachable, 'does', 'do')} not answer`;
    }
    if (servers.stopped > 0) {
        const line = troubles.find((trouble) => trouble.kind === 'database');
        return servers.stopped === 1 && line
            ? stoppedOn(line.programs, line.server_name)
            : `the database of ${plural(servers.stopped, 'server')} stopped`;
    }
    if (servers.failed === 0) return null;
    const line = troubles.find((trouble) => trouble.kind === 'setup_failed');
    return servers.failed === 1 && line
        ? `the setup of ${line.server_name} failed`
        : `the setup of ${plural(servers.failed, 'server')} failed`;
}

/** How everything is, in one sentence. `names` are the sites of a short list, the worst first. */
export function overviewSentence(summary: OverviewSummary, troubles: OverviewTrouble[], names: string[] = []): string {
    const { sites } = summary;
    const total = totalOf(sites);
    const only = names.length === total;
    if (isSilent(summary)) return 'The checks stopped';
    if (sites.down > 0) {
        if (sites.down === 1 && only) return `${names[0]} is down`;
        if (sites.down === total) return `All ${plural(total, 'site')} are down`;
        return `${formatNumber(sites.down)} of ${plural(total, 'site')} ${pluralWord(sites.down, 'is', 'are')} down`;
    }
    const server = serverTrouble(summary, troubles);
    if (server) return `No site is down, but ${server}`;
    if (sites.waiting === total) {
        return total === 1 && only ? `${names[0]} waits for its first deploy` : 'No site is deployed yet';
    }
    return sites.up + sites.slow === total ? 'Everything is up' : 'No site is down';
}

export interface OverviewLine {
    key: string;
    tone: 'bad' | 'warn';
    title: string;
    detail?: string;
    since?: string | null;
    href: string;
    /** The link leads to a list. */
    several?: boolean;
    /** The kind of thing that needs a look. */
    kind: 'site' | 'server' | 'database';
}

type Words = Omit<OverviewLine, 'kind'>;

const named = (names: string[], total: number) =>
    names.join(', ') + (total > names.length ? ` and ${formatNumber(total - names.length)} more` : '');

const manyServers = {
    unreachable: (servers: number) => `${formatNumber(servers)} servers do not answer`,
    failed: (servers: number) => `The setup of ${formatNumber(servers)} servers failed`,
    database: (servers: number) => `The database of ${formatNumber(servers)} servers stopped`,
    alerts: (servers: number) => `${formatNumber(servers)} servers have open alerts`,
};

function alertWords({
    server_name: name,
    alerts,
    levels,
}: Extract<OverviewTrouble, { kind: 'alerts' }>): Pick<OverviewLine, 'title' | 'detail'> {
    const known = [
        {
            alert: 'Disk',
            level: levels?.disk,
            title: (level: string) => `The disk of ${name} is ${level} full`,
            detail: levels?.disk_bytes ? formatDiskUse(levels.disk_bytes) : undefined,
        },
        { alert: 'Memory', level: levels?.memory, title: (level: string) => `The memory of ${name} is ${level} full` },
        { alert: 'CPU load', level: levels?.cpu, title: (level: string) => `The CPU load of ${name} is ${level}` },
    ].filter(({ alert, level }) => alerts.includes(alert) && typeof level === 'number');
    const [first, ...others] = known;
    if (!first || known.length < alerts.length) {
        return {
            title: `${name} has ${pluralWord(alerts.length, 'an open alert', 'open alerts')}`,
            detail: alerts.join(', '),
        };
    }
    return {
        title: first.title(formatPercent(first.level)),
        detail:
            [first.detail, ...others.map(({ alert, level }) => `${alert} ${formatPercent(level)}`)]
                .filter(Boolean)
                .join(' · ') || undefined,
    };
}

/** The sites of a server with this state: on its own page, or in the list that shows only the project of the page. */
function sitesOn(server: { id: string; name: string }, status: string, inProject: (path: string) => string): string {
    const all = `/sites?server=${encodeURIComponent(server.name)}&status=${status}`;
    const list = inProject(all);
    return list === all ? `/servers/${server.id}/sites?status=${status}` : list;
}

type SiteTrouble = Extract<OverviewTrouble, { kind: 'after_deploy' | 'same_answer' | 'sites' | 'site' | 'slow' }>;
type ServerTrouble = Exclude<OverviewTrouble, SiteTrouble>;

/** What is wrong with one site, or with several. */
function siteWords(trouble: SiteTrouble, inProject: (path: string) => string): Words {
    switch (trouble.kind) {
        case 'after_deploy':
            return {
                key: 'after-deploy',
                tone: 'bad',
                title: `${plural(trouble.sites, 'site')} went down after a deploy`,
                detail: named(trouble.names, trouble.sites),
                since: trouble.since,
                href: inProject('/sites?status=after-deploy'),
                several: true,
            };
        case 'same_answer': {
            const { status_code: code, sites } = trouble;
            return {
                key: `answer-${code}`,
                tone: 'bad',
                title:
                    code === 0
                        ? `${plural(sites, 'site')} do not answer`
                        : `${plural(sites, 'site')} answer with ${code >= 400 ? 'error ' : ''}${code}`,
                detail: named(trouble.names, sites),
                since: trouble.since,
                href: inProject(`/sites?status=answer-${code}`),
                several: true,
            };
        }
        case 'sites': {
            const { server_name: name, sites, down } = trouble;
            const only = down === sites;
            return {
                key: `sites-${trouble.server_id}`,
                tone: 'bad',
                title: `${plural(sites, 'site')} on ${name} ${only ? 'are down' : 'have a problem'}`,
                detail: only || down === 0 ? undefined : `${formatNumber(down)} down`,
                since: trouble.since,
                href: sitesOn({ id: trouble.server_id, name }, only ? 'down' : 'problem', inProject),
                several: true,
            };
        }
        case 'site': {
            const { name, server_name: server, problem } = trouble;
            const line = { key: trouble.id, tone: 'bad', href: `/sites/${trouble.id}` } as const;
            if (problem === 'down') {
                return {
                    ...line,
                    title: trouble.after_deploy ? `${name} went down after a deploy` : `${name} is down`,
                    detail: answered(trouble.status_code) ?? `On ${server}`,
                    since: trouble.since,
                };
            }
            return {
                ...line,
                title: problem === 'setup_failed' ? `The setup of ${name} failed` : `${name} could not be deleted`,
                detail: `On ${server}`,
            };
        }
        case 'slow': {
            const [first] = trouble.slowest;
            if (trouble.sites === 1 && first) {
                return {
                    key: 'slow',
                    tone: 'warn',
                    title: `${first.name} is slow`,
                    detail: `It answers in ${formatLatency(first.response_ms)}`,
                    href: `/sites/${first.id}`,
                };
            }
            return {
                key: 'slow',
                tone: 'warn',
                title: `${plural(trouble.sites, 'site')} are slow`,
                detail: named(
                    trouble.slowest.map(({ name, response_ms: ms }) => `${name} ${formatLatency(ms)}`),
                    trouble.sites,
                ),
                href: inProject('/sites?status=slow'),
                several: true,
            };
        }
    }
}

/** What is wrong with a server, or with the database on it. */
function serverWords(trouble: ServerTrouble, inProject: (path: string) => string): Words {
    switch (trouble.kind) {
        case 'unreachable': {
            const { sites, down } = trouble;
            return {
                key: trouble.server_id,
                tone: 'bad',
                title: `${trouble.server_name} does not answer`,
                detail:
                    'Sokmo cannot connect to it' +
                    (sites === 0
                        ? ''
                        : down > 0
                          ? `, and ${formatNumber(down)} of its ${plural(sites, 'site')} ${pluralWord(down, 'is', 'are')} down`
                          : sites === 1
                            ? ', but its site is not down'
                            : `, but none of its ${formatNumber(sites)} sites is down`),
                since: trouble.since,
                href: `/servers/${trouble.server_id}`,
            };
        }
        case 'setup_failed': {
            const labels = setupLabels(trouble);
            const step = Math.min(Math.max(trouble.step, 0), labels.length - 1);
            return {
                key: trouble.server_id,
                tone: 'bad',
                title: `The setup of ${trouble.server_name} failed`,
                detail: `Step ${step + 1} of ${labels.length}: ${labels[step]}`,
                href: `/servers/${trouble.server_id}`,
            };
        }
        case 'database': {
            const { sites, down } = trouble;
            const them = trouble.programs.length > 1 ? 'them' : 'it';
            const use = `${plural(sites, 'site')} ${pluralWord(sites, 'uses', 'use')} ${them}`;
            return {
                key: `database-${trouble.server_id}`,
                tone: 'bad',
                title: stoppedOn(trouble.programs, trouble.server_name),
                detail:
                    down === 0
                        ? `${use}. Pages that need data fail`
                        : down === sites
                          ? `${use}, and ${sites === 1 ? 'it is' : 'all of them are'} down`
                          : `${use}, and ${formatNumber(down)} of them ${pluralWord(down, 'is', 'are')} down`,
                since: trouble.since,
                href: `/servers/${trouble.server_id}`,
            };
        }
        case 'alerts':
            return {
                key: trouble.server_id,
                tone: 'warn',
                ...alertWords(trouble),
                href: `/servers/${trouble.server_id}`,
            };
        case 'servers':
            return {
                key: `servers-${trouble.problem}`,
                tone: trouble.problem === 'alerts' ? 'warn' : 'bad',
                title: manyServers[trouble.problem](trouble.servers),
                detail: named(trouble.names, trouble.servers),
                href: inProject(`/servers?status=${trouble.problem}`),
                several: true,
            };
        case 'restart':
            return trouble.server_id
                ? {
                      key: 'restart',
                      tone: 'warn',
                      title: `${trouble.names[0]} waits for a restart`,
                      detail: 'Its updates work fully after that',
                      href: `/servers/${trouble.server_id}/updates`,
                  }
                : {
                      key: 'restart',
                      tone: 'warn',
                      title: `${plural(trouble.servers, 'server')} wait for a restart`,
                      detail: named(trouble.names, trouble.servers),
                      href: inProject('/servers?status=restart'),
                      several: true,
                  };
    }
}

const isOfSite = (trouble: OverviewTrouble): trouble is SiteTrouble =>
    ['after_deploy', 'same_answer', 'sites', 'site', 'slow'].includes(trouble.kind);

/** What needs a person, one line each. `inProject` keeps the project of the page in a link to a list. */
export function overviewLine(trouble: OverviewTrouble, inProject: (path: string) => string): OverviewLine {
    if (isOfSite(trouble)) return { ...siteWords(trouble, inProject), kind: 'site' };
    const ofDatabase = trouble.kind === 'database' || (trouble.kind === 'servers' && trouble.problem === 'database');
    return { ...serverWords(trouble, inProject), kind: ofDatabase ? 'database' : 'server' };
}

/** The part of each state in a bar. */
export const stateFill: Record<OverviewSiteState, string> = {
    down: 'bg-cell-bad',
    slow: 'bg-cell-warn',
    deploying: 'bg-cell-info',
    unchecked: 'cell-hollow',
    waiting: 'cell-hollow',
    up: 'bg-cell-ok',
};

/** What the line for the other servers says. */
export function restWord({ states, unsettled }: NonNullable<OverviewMap['rest']>): string {
    const parts = siteStates
        .filter((state) => state !== 'up' && states[state] > 0)
        .map((state) => `${formatNumber(states[state])} ${state}`);
    if (parts.length > 0) return parts.slice(0, 2).join(', ');
    if (unsettled) return 'some need a look';
    return states.up > 0 ? `${plural(states.up, 'site')}, all up` : 'no sites';
}

/** What the end of a server's row says: the worst that is true, and where its number leads. */
export function serverWord(
    server: MapServer,
    inProject: (path: string) => string,
): { text: string; href?: string; settled?: boolean } {
    const { states } = server;
    const sites = (status: string) => sitesOn(server, status, inProject);
    const counted = (state: OverviewSiteState) => ({
        text: `${formatNumber(states[state])} ${state}`,
        href: sites(state),
    });
    if (server.status === 'unknown') return { text: 'Unknown' };
    if (server.unreachable_since) return { text: 'does not answer' };
    if (server.status === 'failed') return { text: 'setup failed' };
    if (server.stopped?.length) return { text: 'database stopped' };
    if (states.down > 0) return counted('down');
    if (server.failing > 0) return { text: plural(server.failing, 'problem'), href: sites('problem') };
    if (server.open_alerts?.length) {
        return { text: plural(server.open_alerts.length, 'alert') };
    }
    if (states.slow > 0) return counted('slow');
    if (server.status === 'provisioning') return { text: 'setting up' };
    if (server.status === 'waiting') return { text: 'not connected' };
    if (states.deploying > 0) return counted('deploying');
    if (states.unchecked > 0) return counted('unchecked');
    if (states.waiting > 0) return counted('waiting');
    if (states.up > 0) return { ...counted('up'), settled: true };
    return { text: server.role === 'database' ? 'databases' : 'no sites', settled: true };
}

/** About how high the parts of the wide page are, in pixels. */
const HEAD = 45;
const ROW = 58;
const HOST = 56;
const MEASURED = 138;
const CHART = 227;

/**
 * How the wide page is laid out without an empty half: whether the servers stand beside the lines and the
 * sites, and how many charts fit below the servers there. A single server without a chart below it gets the
 * room for itself.
 */
export function overviewLayout({
    lines,
    sites,
    servers,
    measured,
    rest,
}: {
    lines: number;
    sites: number;
    servers: number;
    /** The servers show their load, memory and disk. */
    measured: boolean;
    rest: boolean;
}): { columns: boolean; charts: number; roomy: boolean } {
    const left = [lines, sites].reduce((sum, rows) => sum + (rows > 0 ? HEAD + rows * ROW : 0), 0);
    const right = measured ? servers * MEASURED : HEAD + (servers + (rest ? 1 : 0)) * HOST;
    const columns = left > 0 && servers > 0 && left + 2 * ROW >= right;
    // The rows grow a little when the charts are higher.
    const charts = columns ? Math.floor((left + ROW - right) / CHART) : 0;
    const roomy = columns && measured && servers === 1 && charts <= 0 && left - right >= 2 * ROW;
    return { columns, charts: Math.min(2, Math.max(0, charts)), roomy };
}
