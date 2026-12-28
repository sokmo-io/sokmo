import { expect, it } from 'vite-plus/test';

import type { HorizonNow } from '@/types/horizon';
import type { SiteDetail } from '@/types/models';

import { horizonNews, MEMORY, usualWorkers } from './horizon';

const site = { id: 'shop', name: 'shop', server_name: 'fra-app-1', horizon: true, setup_status: 'ok' } as SiteDetail;
const can = { in_app: true, missing: null };
const now = (more: Partial<HorizonNow> = {}): HorizonNow => ({
    redis: 'answers',
    there: true,
    runs: 'horizon',
    processes: 3,
    queues: ['default', 'mail'],
    quiet: false,
    app_env: 'production',
    app_env_waits: false,
    ...more,
});
const words = (...asked: Parameters<typeof horizonNews>) => {
    const news = horizonNews(...asked);
    return news && [news.tone, news.title, news.text, news.leads?.to].filter(Boolean).join(' | ');
};

it('counts the memory as it was measured', () => {
    expect(MEMORY).toBe(
        'It takes about 90 MB of memory, and 40 MB more for each process. As it comes, it starts up to 10: about 490 MB.',
    );
    expect(words(site, can, now())).toBe(
        'ok | Horizon is running with 3 processes. | They take about 210 MB of memory. They do the jobs of default and mail.',
    );
    expect(words(site, can, now({ processes: 1, queues: [] }))).toBe(
        'ok | Horizon is running with 1 process. | They take about 130 MB of memory.',
    );
});

it('says after a minute why nobody does a job, and what to do', () => {
    const none = { processes: 0, queues: [] };
    expect(words(site, can, now(none))).toMatch(/^busy \| Horizon is starting/);
    expect(words(site, can, now({ ...none, quiet: true }))).toBe(
        'bad | Horizon runs, but has no process, so every job waits. | Most likely its settings have nothing for APP_ENV=production. Add production under environments in config/horizon.php, and deploy.',
    );
    expect(words(site, can, now({ ...none, quiet: true, app_env: null }))).toContain(
        'nothing for the APP_ENV of this site. Add it under environments',
    );
    expect(words(site, can, now({ ...none, runs: 'nothing' }))).toMatch(/^busy/);
    expect(words(site, can, now({ ...none, runs: 'nothing', quiet: true }))).toBe(
        'bad | Horizon has not run for a minute, so every job waits. | The log of the app says why. | logs',
    );
});

it('names no environment while a new one waits for a restart', () => {
    const none = { processes: 0, queues: [], quiet: true };
    expect(words(site, can, now({ ...none, app_env: null, app_env_waits: true }))).toBe(
        'bad | Horizon runs, but has no process, so every job waits. | Your app does not use the new APP_ENV yet. Restart the app first. | environment',
    );
});

it('calls a Redis stopped only when the server says it', () => {
    expect(words(site, can, now({ redis: 'stopped', runs: 'nothing' }))).toMatch(/^bad \| Redis does not run.*redis$/);
    const silent = words(site, can, now({ redis: 'silent' }));
    expect(silent).toMatch(/^warn \| Redis does not answer\. .*redis$/);
    expect(silent).not.toContain('no job is done');
});

it('says after a failed setup what the server really has', () => {
    const failed = { ...site, setup_status: 'failed' } as SiteDetail;
    const workers = now({ there: false, runs: 'nothing', processes: 0, queues: [] });
    expect(words(failed, can, workers)).toBe(
        'warn | Horizon is not on the server yet. | The last setup failed, so fra-app-1 still has the usual workers. Retry the setup.',
    );
    // The new unit was there before the failure.
    expect(words(failed, can, now())).toMatch(/^ok \| Horizon is running with 3 processes/);
    // The other way round.
    expect(words({ ...failed, horizon: false }, can, now())).toBe(
        'warn | The usual workers are not on the server yet. | The last setup failed, so fra-app-1 still has Horizon. Retry the setup.',
    );
    expect(words(failed, can, null)).toBe(
        'warn | fra-app-1 does not say now what does the jobs. | The last setup failed. Retry the setup.',
    );
    expect(words(failed, can, undefined)).toBeNull();
});

it('knows whose list of queues counts', () => {
    expect(usualWorkers({ horizon: false })).toBe(true);
    expect(usualWorkers({ horizon: true })).toBe(false);
    expect(usualWorkers({ horizon: true }, now())).toBe(false);
    expect(usualWorkers({ horizon: true }, now({ runs: 'usual_worker' }))).toBe(true);
    expect(usualWorkers({ horizon: true }, now({ there: false }))).toBe(true);
    expect(usualWorkers({ horizon: false }, now())).toBe(false);
});

it('tells what is missing, and who does the jobs meanwhile', () => {
    expect(words(site, can, undefined)).toBeNull();
    expect(words(site, can, null)).toMatch(/^neutral \| fra-app-1 does not say now how Horizon is/);
    const waits = { ...site, setup_waiting: true } as SiteDetail;
    expect(words(waits, can, now({ there: false, runs: 'nothing' }))).toBe(
        'busy | Horizon is not on the server yet. | The change is on its way. Until then, fra-app-1 has the usual workers.',
    );
    // Another change waits, and Horizon is there already.
    expect(words(waits, can, now())).toMatch(/^ok \| Horizon is running/);
    expect(words(site, { in_app: true, missing: 'redis' }, undefined)).toMatch(/^warn.*shop has none yet.*redis$/);
    expect(words(site, { in_app: false, missing: null }, now({ runs: 'usual_worker', processes: 0 }))).toMatch(
        /^warn \| The live release has no Horizon. \| One usual worker does the jobs/,
    );
    // The server was cut off before it restarted the workers.
    const failed = { ...site, setup_status: 'failed' } as SiteDetail;
    expect(words(failed, can, now({ runs: 'usual_worker', processes: 0 }))).toMatch(
        /^warn \| Horizon did not start yet. .*Retry the setup.$/,
    );
});
