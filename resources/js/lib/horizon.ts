import { formatList, formatNumber, plural } from '@/lib/format';
import type { Answer } from '@/lib/redis';
import type { HorizonChoice, HorizonMissing, HorizonNow } from '@/types/horizon';
import type { SiteDetail } from '@/types/models';

/** For somebody who never heard of it. */
export const WHAT_IT_IS =
    'A part of Laravel that runs the workers for you. It starts more when many jobs wait, and shows all of them on a page of your app.';

/** In MB, as measured with small jobs. */
const ITSELF = 90;
const EACH = 40;
/** What `config/horizon.php` allows as it comes. */
const USUAL_MOST = 10;

const memoryOf = (processes: number) => `${formatNumber(ITSELF + EACH * processes)} MB`;

export const MEMORY = `It takes about ${ITSELF} MB of memory, and ${EACH} MB more for each process. As it comes, it starts up to ${USUAL_MOST}: about ${memoryOf(USUAL_MOST)}.`;

/** What has to come first, and the word on the button that leads there. All of it is done on the page Redis. */
export function missingWords(missing: HorizonMissing, site: Pick<SiteDetail, 'name' | 'server_name'>) {
    switch (missing) {
        case 'agent':
            return {
                text: `Horizon needs Redis, and for that ${site.server_name ?? 'the server'} needs a newer sokmo-agent.`,
                button: 'Update the agent',
            };
        case 'redis':
            return { text: `Horizon needs Redis, and ${site.name} has none yet.`, button: 'Add Redis' };
        case 'queue':
            return {
                text: `Horizon does only jobs in Redis, and the queue of ${site.name} is not there yet.`,
                button: 'Move the queue',
            };
    }
}

export interface HorizonNews extends Answer {
    /** Where a person can do something about it. */
    leads?: { to: 'redis' | 'logs' | 'environment'; button: string };
}

/** The usual workers do the jobs, and their list of queues counts. */
export const usualWorkers = (site: Pick<SiteDetail, 'horizon'>, now?: HorizonNow | null) =>
    now ? !now.there || now.runs === 'usual_worker' : !site.horizon;

/** What stands on the server when it is not what the site chose. The top of the page says why a setup failed, and tries it again. */
function notThereYet(site: SiteDetail, now: HorizonNow | null | undefined): HorizonNews | null {
    const server = site.server_name ?? 'The server';
    const failed = site.setup_status === 'failed' && !site.setup_waiting;
    if (!now)
        return failed && now === null
            ? {
                  tone: 'warn',
                  title: `${server} does not say now what does the jobs.`,
                  text: 'The last setup failed. Retry the setup.',
              }
            : null;
    if (now.there === Boolean(site.horizon)) return null;
    const [chosen, has] = site.horizon ? ['Horizon is', 'the usual workers'] : ['The usual workers are', 'Horizon'];
    if (failed)
        return {
            tone: 'warn',
            title: `${chosen} not on the server yet.`,
            text: `The last setup failed, so ${server} still has ${has}. Retry the setup.`,
        };
    if (site.setup_status === 'unknown') return null;
    if (site.setup_waiting || (site.setup_status ?? 'ok') !== 'ok')
        return {
            tone: 'busy',
            title: `${chosen} not on the server yet.`,
            text: `The change is on its way. Until then, ${server} has ${has}.`,
        };
    return {
        tone: 'warn',
        title: `${chosen} not on the server.`,
        text: `${server} still has ${has}. Run the setup again on the page Overview.`,
    };
}

/** Why Redis keeps Horizon from its work. */
function redisNews({ redis }: HorizonNow): HorizonNews | null {
    if (redis === 'answers') return null;
    const leads = { to: 'redis', button: 'Open Redis' } as const;
    return redis === 'stopped'
        ? {
              tone: 'bad',
              title: 'Redis does not run, so no job is done.',
              text: 'Horizon goes on when Redis is back.',
              leads,
          }
        : {
              tone: 'warn',
              title: 'Redis does not answer.',
              text: 'It may only be busy, so Sokmo cannot tell now whether jobs are done. It asks again by itself.',
              leads,
          };
}

/** Horizon has run without a process for a minute. */
function noProcess({ app_env, app_env_waits }: HorizonNow): HorizonNews {
    const title = 'Horizon runs, but has no process, so every job waits.';
    if (app_env_waits)
        return {
            tone: 'bad',
            title,
            text: 'Your app does not use the new APP_ENV yet. Restart the app first.',
            leads: { to: 'environment', button: 'Open Environment' },
        };
    return {
        tone: 'bad',
        title,
        text: `Most likely its settings have nothing for ${
            app_env ? `APP_ENV=${app_env}` : 'the APP_ENV of this site'
        }. Add ${app_env ?? 'it'} under environments in config/horizon.php, and deploy.`,
    };
}

/** How the Horizon of a site is. Null while the server is asked. */
export function horizonNews(
    site: SiteDetail,
    choice: HorizonChoice | null | undefined,
    now: HorizonNow | null | undefined,
): HorizonNews | null {
    const waits = notThereYet(site, now);
    if (waits) return waits;
    if (choice?.missing) {
        const { text, button } = missingWords(choice.missing, site);
        return { tone: 'warn', title: 'Horizon cannot do its work.', text, leads: { to: 'redis', button } };
    }
    if (now === undefined) return null;
    if (now === null)
        return {
            tone: 'neutral',
            title: `${site.server_name ?? 'The server'} does not say now how Horizon is.`,
            text: 'Sokmo asks again by itself.',
        };
    const redis = redisNews(now);
    if (redis) return redis;
    if (now.runs === 'usual_worker' && choice?.in_app && site.setup_status === 'failed')
        return {
            tone: 'warn',
            title: 'Horizon did not start yet.',
            text: 'The last setup failed, so a usual worker still does the jobs. Retry the setup.',
        };
    if (now.runs === 'usual_worker')
        return {
            tone: 'warn',
            title: 'The live release has no Horizon.',
            text: 'One usual worker does the jobs. Horizon comes back with a release that has laravel/horizon.',
        };
    if (now.runs === 'horizon' && now.processes > 0)
        return {
            tone: 'ok',
            title: `Horizon is running with ${plural(now.processes, 'process', 'processes')}.`,
            text: `${now.processes === 1 ? 'It takes' : 'They take'} about ${memoryOf(now.processes)} of memory.${
                now.queues.length
                    ? ` ${now.processes === 1 ? 'It does' : 'They do'} the jobs of ${formatList(now.queues)}.`
                    : ''
            }`,
        };
    if (!now.quiet) return { tone: 'busy', title: 'Horizon is starting.', text: 'This takes a few seconds.' };
    if (now.runs === 'horizon') return noProcess(now);
    return {
        tone: 'bad',
        title: 'Horizon has not run for a minute, so every job waits.',
        text: 'The log of the app says why.',
        leads: { to: 'logs', button: 'Open the log' },
    };
}
