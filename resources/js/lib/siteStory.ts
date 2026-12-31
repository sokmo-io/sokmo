/*
 * What a page says when something is wrong with a site, in one order: how the site is now, why, and one next step.
 * A step is only there if it can work now and this person may take it.
 */

import { partName } from '@/components/icons/Chips';
import { formatList, plural, shortSha } from '@/lib/format';
import type { GuideName } from '@/lib/guides';
import { isHostKeyMismatch } from '@/lib/hostKey';
import { stepName } from '@/lib/status';
import { checkEnvKey } from '@/lib/validate';
import { changeSentence, nearestChange } from '@/lib/whatChanged';
import type {
    Daemon,
    DeploymentCause,
    DeploymentDetail,
    DeploymentRow,
    DeploymentStep,
    FailedBuild,
    LogLine,
    SiteChange,
    SiteDetail,
    WhatChanged,
    WhereItStops,
} from '@/types/models';
import type { SiteDatabaseStopped } from '@/types/pages';

export type StoryStep =
    | { kind: 'rollback'; sha: string }
    | { kind: 'restart-web' }
    | { kind: 'restart-all' }
    | { kind: 'deploy-log'; deployment: string; running?: boolean }
    | { kind: 'app-log' }
    | { kind: 'server'; server: string }
    | { kind: 'host-key'; server: string }
    | { kind: 'build'; url: string; sha: string }
    | { kind: 'environment'; key: string }
    | { kind: 'extensions'; ids: string[]; label: string }
    | { kind: 'redeploy' }
    | { kind: 'github' }
    | { kind: 'change'; change: SiteChange }
    | { kind: 'log-line'; line: number; label?: string };

export interface SiteStory {
    /** It follows the title: `ok` only when the site is fine, `warn` only when the title names what needs a look. */
    tone: 'bad' | 'warn' | 'ok';
    /** How the site is now. */
    title: string;
    /** Why, in sentences. Only what the panel knows, never a guess. */
    facts: string[];
    /** On a site that is fine: what did not go live, in a few words. */
    news?: { tone: 'bad' | 'warn'; text: string };
    /** What to do next: the page's one primary button. */
    step: StoryStep | null;
    more: StoryStep[];
    /** Explains what `facts` say, when the site does not work. */
    guide?: GuideName;
}

/** What the check of the live release did, when the app did not follow the switch. */
const checked = ({ restored_at: restored }: SiteDetail, latest?: Pick<DeploymentRow, 'created_at'>) =>
    restored && latest && Date.parse(latest.created_at) <= Date.parse(restored) ? LOOKED : RESTARTED;

const siteDown = (site: SiteDetail) => site.status === 'down' && !site.release_unknown;

/** The switch happened, but not the restart after it. */
const behind = ({ release_sha: live, running_sha: runs }: SiteDetail) =>
    live && runs ? `${shortSha(live)} is in place, but the app still runs ${shortSha(runs)}.` : null;

/** The first thing to know, also when the news is about a deploy or a build. */
export function siteState(site: SiteDetail, down = siteDown(site)): string {
    if (down) return 'This site is down.';
    if (site.release_unknown) return 'The live release is unknown.';
    if (!site.release_sha) return 'Nothing is live yet.';
    const sha = shortSha(site.release_sha);
    const late = behind(site);
    if (late) return late;
    return site.status === 'up' ? `The site is up on ${sha}.` : `${sha} is live.`;
}

const SERVER_TROUBLE = 'The site is up, but its server needs a look.';

/** Whether the release before still serves, so that what failed is news and no alarm. */
export const isFine = (site: SiteDetail) =>
    Boolean(site.release_sha) && !site.release_unknown && !siteDown(site) && !behind(site);

function deployNews({ sha, status, cause }: Pick<DeploymentRow, 'sha' | 'status' | 'cause'>): SiteStory['news'] {
    if (cause === 'domain') return { tone: 'warn', text: `Visitors did not reach ${shortSha(sha)}.` };
    return status === 'rolled_back'
        ? { tone: 'warn', text: `${shortSha(sha)} was rolled back.` }
        : { tone: 'bad', text: `The deploy of ${shortSha(sha)} failed.` };
}

/** The steps before the switch: visitors never get a release that fails at one of them. */
const BEFORE_SWITCH = ['download', 'link_shared', 'migrate', 'before_live', 'try_release'];

const failedStep = (steps: DeploymentStep[]) => steps.find((step) => step.status === 'failed');

/** "a1b2c3d failed at “Run migrations”" */
function failedAt(sha: string, steps: DeploymentStep[]): string {
    const step = failedStep(steps);
    return step ? `${shortSha(sha)} failed at “${stepName(step)}”` : `The deploy of ${shortSha(sha)} failed`;
}

/** What a deploy that did not work left behind. `live`: its release serves now, and nothing went live since. */
function outcome(
    deployment: Pick<DeploymentRow, 'sha' | 'status' | 'cause' | 'restored_healthy'>,
    steps: DeploymentStep[],
    restored?: string | null,
    live = false,
): string {
    if (deployment.cause === 'domain') {
        return `${shortSha(deployment.sha)} works, but visitors did not reach it, so Sokmo kept it live.`;
    }
    const failed = failedAt(deployment.sha, steps);
    const before = restored ? shortSha(restored) : 'the release before it';
    if (deployment.restored_healthy === false) {
        return `${failed}. Sokmo put ${before} back, but that failed its check too.`;
    }
    if (deployment.status === 'rolled_back' || deployment.restored_healthy) {
        return `${failed}, so Sokmo put ${before} back.`;
    }
    // The release was only tried, on a PHP of its own.
    const key = failedStep(steps)?.key ?? '';
    const tried = key === 'try_release';
    if (tried && live) {
        const server = deployment.cause === 'server' ? ' The server has a problem.' : '';
        return `${failed}. It is the live release, and its cached settings may have changed.${server}`;
    }
    if (deployment.cause === 'server') {
        const early = BEFORE_SWITCH.includes(key);
        if (early && live) return `${failed}. The server has a problem.`;
        return `${failed}. The server has a problem, so Sokmo did not ${early ? 'switch to it' : 'roll back'}.`;
    }
    return tried ? `${failed}, so Sokmo did not switch to it.` : `${failed}.`;
}

function findings(deployment: Pick<DeploymentRow, 'findings'>, cause?: DeploymentCause | null) {
    const facts = (deployment.findings ?? []).map(({ message, action }) => `${message}. ${action}`);
    const warning = 'Its migrations have already run and were not reversed';
    if (facts.length && (cause?.message?.includes(warning) || cause?.detail?.includes(warning))) {
        facts.push(`${warning}.`);
    }
    return facts;
}

const RESTARTED = 'The deploy stopped before the restart. Sokmo restarted the app once, and that did not help.';
const LOOKED = 'Sokmo went back to an older copy of itself, so it did not restart the app. Look at the server first.';
const NO_WAY_BACK = 'There is no earlier healthy release to go back to.';
const MAYBE_SERVER = 'The server may be the problem.';

function buildSentence({ sha, reason }: FailedBuild): string {
    switch (reason) {
        case 'timed_out':
            return `The build of ${sha} took too long on GitHub and was stopped, so it was not deployed.`;
        case 'not_started':
            return `GitHub could not start the build of ${sha}, so it was not deployed. Check the workflow file.`;
        default:
            return `The build of ${sha} failed on GitHub, so it was not deployed.`;
    }
}

const stoppedSentence = ({ kind, runs, server_name: server }: SiteDatabaseStopped) =>
    runs
        ? `${partName(kind)} on ${server} runs, but it takes no connections.`
        : `${partName(kind)} on ${server} does not run.`;

const stopped = (daemon: Daemon) =>
    Boolean(daemon.stopped_at) || ['failed', 'inactive'].includes(daemon.status.toLowerCase());

/** The banner of a site's page, or null when there is nothing to say. */
export function siteStory({
    site,
    latest,
    steps,
    daemons,
    failedBuild,
    rollbackSha,
    canDeploy,
    canRestart,
    toldDown = false,
    answersAgain = false,
    changed,
    reason,
    databaseStopped,
}: {
    site: SiteDetail;
    latest?: DeploymentRow;
    /** The steps of `latest`. */
    steps: DeploymentStep[];
    daemons: Daemon[];
    failedBuild?: FailedBuild | null;
    /** The healthy release that a rollback would restore, if there is one. */
    rollbackSha?: string | null;
    canDeploy: boolean;
    canRestart: boolean;
    /** The team was told that the site is down, and it did not come back since. */
    toldDown?: boolean;
    /** The team was told that the site is down. It answers again, and Sokmo makes sure that it stays. */
    answersAgain?: boolean;
    /** What changed before it went down. */
    changed?: WhatChanged | null;
    /** Where it stops, when a fact says so. */
    reason?: WhereItStops['reason'];
    /** The program with its data takes no connections. The check of a site often does not notice. */
    databaseStopped?: SiteDatabaseStopped | null;
}): SiteStory | null {
    const down = siteDown(site) || (toldDown && !site.release_unknown);
    const running = latest?.status === 'running' || latest?.status === 'queued';
    // A build that somebody stopped broke nothing. A version that visitors reach by now is as good as any.
    const over = latest?.build_stopped || (latest?.cause === 'domain' && (!down || latest.reached));
    const broken = !over && (latest?.status === 'failed' || latest?.status === 'rolled_back') ? latest : undefined;
    const again = broken?.release_id != null && broken.release_id === site.release_id;
    const log: StoryStep | null = latest
        ? { kind: 'deploy-log', deployment: latest.id, ...(running && { running }) }
        : null;
    const server: StoryStep | null = site.server_id ? { kind: 'server', server: site.server_id } : null;
    const build: StoryStep | null = failedBuild ? { kind: 'build', url: failedBuild.url, sha: failedBuild.sha } : null;
    const title = siteState(site, down);
    const late = behind(site);
    const restart: StoryStep | null = canRestart ? { kind: 'restart-all' } : null;

    const story = (tone: SiteStory['tone'], facts: string[], ...steps: Array<StoryStep | null>): SiteStory => {
        const [step = null, ...more] = steps.filter((entry) => entry !== null);
        return { tone, title, facts, step, more, ...(tone === 'bad' && { guide: 'site-down' }) };
    };

    if (site.release_unknown) {
        return story(
            'warn',
            [
                `Sokmo keeps asking the server for a day. To look yourself, check where ${site.base_dir}/current points before you deploy again.`,
            ],
            server,
            broken ? log : null,
        );
    }

    if (down) {
        const alsoBuild = failedBuild ? [buildSentence(failedBuild)] : [];
        if (site.server_unreachable) {
            return {
                ...story(
                    'bad',
                    [`Its server${site.server_name ? `, ${site.server_name},` : ''} does not answer.`],
                    server,
                ),
                guide: 'server-silent',
            };
        }
        if (running && latest) {
            return story('bad', [`A deploy of ${shortSha(latest.sha)} is on its way.`], log);
        }
        if (late) return story('bad', [late, checked(site, latest)], restart, log);
        // Another version would not help.
        const kept = broken?.cause === 'domain' && again ? outcome(broken, steps) : null;
        if (reason?.part === 'visitors') {
            const repair = reason.repair ? ` ${reason.repair}` : '';
            return story(
                'bad',
                [`${reason.text}${repair}`, ...(kept ? [kept] : []), ...alsoBuild],
                broken ? log : null,
                build,
            );
        }
        if (broken && (broken.restored_healthy === false || broken.cause === 'server')) {
            const known = findings(broken);
            if (broken.restored_healthy === false && known.length === 0) known.push(MAYBE_SERVER);
            return story('bad', [outcome(broken, steps, site.release_sha, again), ...known], server, log);
        }
        if (databaseStopped) {
            return {
                ...story(
                    'bad',
                    [`Its database does not answer: ${stoppedSentence(databaseStopped)}`],
                    { kind: 'server', server: databaseStopped.server_id },
                    { kind: 'app-log' },
                ),
                guide: 'database-stopped',
            };
        }
        const web = daemons.find((daemon) => daemon.kind === 'web');
        const webStopped = web && stopped(web) ? ['The web process does not run.'] : [];
        // What is found now goes first: the deploy says only how it was then.
        if (broken && kept && !reason && webStopped.length === 0) {
            return story('bad', [kept, ...findings(broken), ...alsoBuild], log, build);
        }
        // Only a deploy that is live can be why the site is down.
        if (broken?.status === 'failed' && again && !kept) {
            const step = failedStep(steps);
            // A deploy of the live release can also fail before that.
            const switched = steps.some(({ key, status }) => key === 'switch' && status === 'ok');
            return story(
                'bad',
                [
                    switched && step
                        ? `${shortSha(broken.sha)} went live and failed at “${stepName(step)}”.`
                        : outcome(broken, steps, null, again),
                    ...findings(broken),
                    ...webStopped,
                    ...(rollbackSha ? [] : [NO_WAY_BACK]),
                    ...alsoBuild,
                ],
                rollbackSha && canDeploy ? { kind: 'rollback', sha: shortSha(rollbackSha) } : null,
                log,
                build,
            );
        }
        const near = nearestChange(changed);
        return story(
            'bad',
            [
                ...webStopped,
                // That the app does not run is said once.
                ...(reason && (webStopped.length === 0 || reason.part !== 'app') ? [reason.text] : []),
                ...(webStopped.length === 0 && !reason ? ['Its health check gets no good answer.'] : []),
                ...(near && changed ? [changeSentence(near, changed.since)] : []),
                ...(broken ? [`Before that, ${outcome(broken, steps, site.release_sha)}`] : []),
                ...alsoBuild,
            ],
            webStopped.length > 0 && canRestart ? { kind: 'restart-web' } : null,
            near && { kind: 'change', change: near },
            { kind: 'app-log' },
            build,
        );
    }

    if (databaseStopped && site.release_sha) {
        return {
            ...story('bad', [`${stoppedSentence(databaseStopped)} Pages that need data fail.`], {
                kind: 'server',
                server: databaseStopped.server_id,
            }),
            title:
                site.status === 'up'
                    ? 'The site is up, but its database does not answer.'
                    : 'The database of this site does not answer.',
            guide: 'database-stopped',
        };
    }
    // Whoever repairs the site looks for this. News about a deploy can wait the two minutes.
    if (answersAgain && !late) {
        return { ...story('ok', ['Making sure that it stays.']), title: 'This site answers again.' };
    }
    if (running) return null;
    if (late) return story('warn', [checked(site, latest)], restart, log);
    const fine = isFine(site);
    const buildIsNewer = failedBuild && (!broken || Date.parse(failedBuild.failed_at) >= Date.parse(broken.created_at));
    if (failedBuild && buildIsNewer) {
        return {
            ...story(fine ? 'ok' : 'warn', [buildSentence(failedBuild)], build, broken ? log : null),
            ...(fine && { news: { tone: 'bad', text: `The build of ${failedBuild.sha} failed on GitHub.` } }),
        };
    }
    if (!broken) return null;
    const facts = [outcome(broken, steps, site.release_sha, again), ...findings(broken)];
    if (failedBuild) facts.push(buildSentence(failedBuild));
    if (broken.cause === 'server') {
        return { ...story('warn', facts, server, log, build), ...(fine && { title: SERVER_TROUBLE }) };
    }
    // Nothing is live and no newer build waits: what was missing may be there now.
    const redeploy: StoryStep | null = !site.release_sha && canDeploy ? { kind: 'redeploy' } : null;
    return { ...story(fine ? 'ok' : 'warn', facts, log, redeploy, build), ...(fine && { news: deployNews(broken) }) };
}

/**
 * The environment key a cause is about, when the text names exactly one and
 * says it is missing ("ORDER_EXPORT_BUCKET isn't set"). Anything less certain
 * returns null.
 */
export function missingEnvKey(cause: DeploymentCause): string | null {
    const text = `${cause.summary} ${cause.detail ?? cause.message ?? ''}`;
    if (!/\b(isn[’']t set|is not set|not set|missing|undefined|empty|is required)\b/i.test(text)) {
        return null;
    }
    const keys = new Set(text.match(/\b[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+\b/g) ?? []);
    const [key] = keys;
    return keys.size === 1 && !checkEnvKey(key) ? key : null;
}

export const unknownError = 'Sokmo could not tell which line explains the failure.';

function logStep(line: number, cause?: DeploymentCause | null): StoryStep {
    if (cause?.error_line === undefined) return { kind: 'log-line', line };
    return { kind: 'log-line', line, label: cause.error_line === null ? 'See the failed step' : 'See the error' };
}

export function failedLog(log: LogLine[], cause: DeploymentCause | null | undefined, steps: DeploymentStep[]) {
    const key = failedStep(steps)?.key;
    const line = errorLine(log, cause, key);
    return { line, error: cause?.error_line === null ? null : line };
}

/** Start at the failed step when none of its lines explains the failure. */
export function errorLine(log: LogLine[], cause?: DeploymentCause | null, stepKey?: string | null): number | null {
    const at = (index: number) => (index < 0 ? null : (log[index].n ?? index + 1));
    if (cause?.error_line !== undefined) {
        return cause.error_line ?? at(log.findIndex((line) => line.step_key === stepKey));
    }
    // A step that went well can print an error too: the step that failed goes first.
    const find = (test: (line: LogLine) => boolean) => {
        const own = stepKey ? log.findIndex((line) => line.step_key === stepKey && test(line)) : -1;
        return own < 0 ? log.findIndex(test) : own;
    };
    if (cause) {
        const key = missingEnvKey(cause);
        const said = cause.detail?.trim();
        const exact = find((line) => (key ? line.msg.includes(key) : Boolean(said) && line.msg.trim() === said));
        if (exact !== -1) return at(exact);
    }
    return at(find((line) => line.kind === 'err'));
}

/** What a release lacked, in one sentence instead of the command that stopped. */
function lackedSentence(lacked: NonNullable<DeploymentCause['extensions']>, newest: boolean): string {
    const of = (list: typeof lacked) =>
        `the PHP ${list.length > 1 ? 'extensions' : 'extension'} ${formatList(list.map(({ name }) => name))}`;
    const them = (list: typeof lacked) => (list.length > 1 ? 'them' : 'it');
    const away = lacked.filter(({ on }) => !on);
    if (!newest) return `It needed ${of(lacked)}.`;
    if (away.length === 0) return `It needed ${of(lacked)}. The site has ${them(lacked)} now.`;
    const never = away.filter(({ id }) => !id);
    const offer = never.length > 0 ? ` Sokmo does not offer ${formatList(never.map(({ name }) => name))}.` : '';
    return `It needs ${of(away)}, and this site does not have ${them(away)}.${offer}`;
}

/** Sokmo writes these words itself, in the engine. */
const isFullDisk = ({ findings }: Pick<DeploymentRow, 'findings'>) =>
    (findings ?? []).some(({ message }) => /^The disk (is full|of the server )/.test(message));

export interface DeployStory extends SiteStory {
    guide: GuideName;
    /** The words of the failed step itself, shown as it printed them. */
    said: string | null;
}

function failureText(steps: DeploymentStep[], cause?: DeploymentCause | null) {
    const quote = cause?.detail?.trim() || cause?.message?.trim() || null;
    const text = `${cause?.summary ?? ''} ${quote ?? ''}`;
    const key = cause && !failedStep(steps)?.key?.startsWith('build_') ? missingEnvKey(cause) : null;
    return {
        text,
        key,
        said: quote === cause?.migration_failure ? null : quote,
        unknown: cause?.error_line === null && !quote,
    };
}

/** The banner of a deploy that failed or was rolled back, or null for any other. */
export function deployStory({
    deployment,
    site,
    steps,
    cause,
    line,
    newest,
    rollbackSha,
    envKeys,
    canDeploy,
    canManage,
}: {
    deployment: DeploymentDetail;
    site: SiteDetail;
    steps: DeploymentStep[];
    cause?: DeploymentCause | null;
    /** From `errorLine`. */
    line: number | null;
    /** No deploy of this site came after it. */
    newest: boolean;
    rollbackSha?: string | null;
    /** The names that the site's environment has now. */
    envKeys: string[];
    canDeploy: boolean;
    canManage: boolean;
}): DeployStory | null {
    if (deployment.status !== 'failed' && deployment.status !== 'rolled_back') return null;
    const down = siteDown(site);
    const restored = deployment.status === 'rolled_back' || deployment.restored_healthy != null;
    const { text, key, said, unknown } = failureText(steps, cause);
    const again = newest && deployment.release_id != null && deployment.release_id === site.release_id;
    const another = down && newest && deployment.reached;
    const facts = [
        cause?.migration_failure ?? outcome(deployment, steps, restored ? deployment.previous_sha : null, again),
        ...(another ? ['Visitors reached it later, so this is another outage.'] : findings(deployment, cause)),
    ];
    const wanted: Array<StoryStep | null | false | undefined> = [];
    const lacked = cause?.extensions ?? [];
    const add = lacked.flatMap(({ id, on, name }) => (id && !on ? [{ id, name }] : []));
    if (lacked.length > 0) facts.push(lackedSentence(lacked, newest));

    if (!newest) {
        facts.push('A newer deploy came after this one.');
    } else {
        if (down && deployment.restored_healthy === false && !deployment.findings?.length) facts.push(MAYBE_SERVER);
        const hostKey = isHostKeyMismatch(text);
        const keyIsSet = key !== null && envKeys.includes(key);
        // The server can have it already: the panel takes its copy only after a deploy that succeeded.
        const ownKey = key === 'APP_KEY';
        if (key) {
            facts.push(
                keyIsSet
                    ? `${key} was not set then. It is in the environment now.`
                    : ownKey
                      ? 'Sokmo makes APP_KEY on the server in the first deploy. Another one can’t read what the app encrypted with it.'
                      : `${key} is not in this site’s environment.`,
            );
        }
        const rollback = down && deployment.release_id === site.release_id && deployment.cause !== 'domain';
        if (rollback && !rollbackSha) facts.push(NO_WAY_BACK);
        const onServer =
            deployment.cause === 'server' ||
            (down && (deployment.restored_healthy === false || site.server_unreachable));
        wanted.push(
            hostKey && site.server_id ? { kind: 'host-key', server: site.server_id } : null,
            onServer && !hostKey && site.server_id ? { kind: 'server', server: site.server_id } : null,
            rollback && !onServer && rollbackSha && canDeploy ? { kind: 'rollback', sha: shortSha(rollbackSha) } : null,
            key !== null && !keyIsSet && !ownKey && canManage && { kind: 'environment', key },
            keyIsSet && canDeploy && { kind: 'redeploy' },
            add.length > 0 &&
                canManage && {
                    kind: 'extensions',
                    ids: add.map(({ id }) => id),
                    label: `Add ${add.length > 1 ? plural(add.length, 'extension') : add[0].name}`,
                },
            lacked.length > 0 && lacked.every(({ on }) => on) && canDeploy && { kind: 'redeploy' },
            key === null && canManage && /github app/i.test(text) && { kind: 'github' },
        );
    }
    if (line !== null) wanted.push(logStep(line, cause));
    if (unknown) facts.push(unknownError);

    const [step = null, ...more] = wanted.filter((entry): entry is StoryStep => Boolean(entry));
    const fine = isFine(site);
    const serverTrouble = fine && newest && deployment.cause === 'server';
    return {
        // A deploy that failed long ago is no alarm.
        tone: down && newest ? 'bad' : fine && !serverTrouble ? 'ok' : 'warn',
        title: serverTrouble ? SERVER_TROUBLE : siteState(site),
        facts,
        ...(fine && !serverTrouble && { news: deployNews(deployment) }),
        said: key || lacked.length > 0 || deployment.findings?.length ? null : said,
        guide: 'failed-deploy',
        ...(isFullDisk(deployment) && { guide: 'disk-full' as const }),
        step,
        more,
    };
}
