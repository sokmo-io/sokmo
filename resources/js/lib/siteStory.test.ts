import { describe, expect, it } from 'vite-plus/test';

import { siteDetail } from './siteTesting';
import type {
    Daemon,
    DeploymentDetail,
    DeploymentRow,
    DeploymentStep,
    FailedBuild,
    LogLine,
    SiteDetail,
} from '@/types/models';

import { deployStory, errorLine, missingEnvKey, siteStory } from './siteStory';

const site = siteDetail({ server_id: 'sg-1', server_name: 'sg-prod-1', release_id: 1, release_sha: 'b7e21d0' });
const down: SiteDetail = { ...site, status: 'down' };
const failed: DeploymentRow = {
    id: 'run',
    release_id: 2,
    sha: 'e19c3f4',
    message: 'Cache the cart',
    trigger: 'push',
    actor: 'GitHub',
    status: 'failed',
    cause: 'app',
    findings: null,
    restored_healthy: null,
    created_at: '2026-12-21T10:00:00Z',
};
const steps: DeploymentStep[] = [
    { position: 1, key: 'download', label: 'Download the release', status: 'ok' },
    { position: 2, key: 'switch', label: 'Switch to the new release', status: 'ok' },
    { position: 3, key: 'health_check', label: 'Check the site is up', status: 'failed' },
];
const daemon = (kind: Daemon['kind'], status: string): Daemon => ({
    kind,
    unit_name: `shop-${kind}.service`,
    status,
    last_run_at: null,
    last_run_failed: null,
    checked_at: null,
    stopped_at: null,
});
const build: FailedBuild = {
    site: { id: 'shop', name: 'shop' },
    sha: 'a1b2c3d',
    message: 'Add gift cards',
    reason: 'failed',
    url: 'https://github.com/acme/shop/actions/runs/30',
    failed_at: '2026-12-21T11:00:00Z',
    live_sha: 'b7e21d0',
    live_unknown: false,
};

function story(props: Partial<Parameters<typeof siteStory>[0]> = {}) {
    return siteStory({
        site,
        steps,
        daemons: [daemon('web', 'active')],
        canDeploy: true,
        canRestart: true,
        ...props,
    });
}
const kinds = (told: ReturnType<typeof story>) => [told?.step?.kind, ...(told?.more ?? []).map((step) => step.kind)];

describe('a change just before a site went down', () => {
    const changed = {
        since: '2026-12-21T10:02:00Z',
        hours: 48,
        more: 0,
        sees_updates: true,
        changes: [
            {
                kind: 'environment' as const,
                what: 'DB_PASSWORD was changed',
                note: null,
                by: 'Jo',
                agent: false,
                at: '2026-12-21T10:01:00Z',
                good_minutes: null,
                deployment: null,
                server: null,
            },
        ],
    };

    it('is a fact of the banner and the next step', () => {
        const told = story({ site: down, changed });
        expect(told?.facts).toContain('1 minute before that: DB_PASSWORD was changed.');
        expect(told?.step?.kind).toBe('change');
        expect(told?.more.map((step) => step.kind)).toEqual(['app-log']);
    });

    it('comes after a restart when the web process does not run', () => {
        const told = story({ site: down, changed, daemons: [daemon('web', 'failed')] });
        expect(told?.step?.kind).toBe('restart-web');
        expect(told?.more[0]?.kind).toBe('change');
    });
});

describe('the banner of a site', () => {
    it('says nothing while the site is fine or a deploy is on its way', () => {
        expect(story()).toBeNull();
        expect(story({ latest: { ...failed, status: 'succeeded' } })).toBeNull();
        expect(story({ latest: { ...failed, status: 'running' }, failedBuild: build })).toBeNull();
    });

    it('says nothing about a build that somebody stopped', () => {
        expect(story({ latest: failed })).not.toBeNull();
        expect(story({ latest: { ...failed, release_id: undefined, build_stopped: true } })).toBeNull();
    });

    it('offers a rollback when the failed deploy is live and there is a way back', () => {
        const live = { ...down, release_id: 2, release_sha: 'e19c3f4' };
        const told = story({ site: live, latest: failed, rollbackSha: 'b7e21d0ffffffff' });
        expect(told?.title).toBe('This site is down.');
        expect(told?.facts).toEqual(['e19c3f4 went live and failed at “Health check”.']);
        expect(told?.step).toEqual({ kind: 'rollback', sha: 'b7e21d0' });
        expect(kinds(told)).toEqual(['rollback', 'deploy-log']);

        // Not for someone who may not, and it says so when there is no release to go back to.
        expect(kinds(story({ site: live, latest: failed, rollbackSha: 'b7e21d0', canDeploy: false }))).toEqual([
            'deploy-log',
        ]);
        const stuck = story({ site: live, latest: failed });
        expect(kinds(stuck)).toEqual(['deploy-log']);
        expect(stuck?.facts.at(-1)).toBe('There is no earlier healthy release to go back to.');
    });

    it('says that a deploy went live only when it came to the switch', () => {
        const live = { ...down, release_id: 2, release_sha: 'e19c3f4' };
        const early: DeploymentStep[] = [
            { position: 1, key: 'download', label: 'Download the release', status: 'failed' },
            { position: 2, key: 'switch', label: 'Switch to the new release', status: 'skipped' },
        ];
        const told = story({ site: live, latest: failed, steps: early, rollbackSha: 'b7e21d0' });
        expect(told?.facts).toEqual(['e19c3f4 failed at “Download”.']);
        expect(kinds(told)).toEqual(['rollback', 'deploy-log']);
        const waits = early.map((step) => ({ ...step, status: step.key === 'switch' ? 'pending' : step.status }));
        expect(story({ site: live, latest: failed, steps: waits as DeploymentStep[] })?.facts[0]).not.toContain(
            'went live',
        );
        const refused: DeploymentStep[] = [
            { position: 1, key: 'download', label: 'Download the release', status: 'ok' },
            { position: 2, key: 'switch', label: 'Switch to the new release', status: 'failed' },
        ];
        expect(story({ site: live, latest: failed, steps: refused })?.facts[0]).toBe('e19c3f4 failed at “Switch”.');
    });

    it('does not blame a deploy that never went live', () => {
        const told = story({ site: down, latest: failed, rollbackSha: 'c0ffee0' });
        expect(told?.facts[0]).toBe('Its health check gets no good answer.');
        expect(kinds(told)).toEqual(['app-log']);
    });

    it('points at the server when the server is the cause', () => {
        expect(kinds(story({ site: { ...down, server_unreachable: true }, latest: failed }))).toEqual(['server']);
        const both = { ...failed, status: 'rolled_back', restored_healthy: false } as const;
        const told = story({ site: down, latest: both, rollbackSha: 'c0ffee0' });
        expect(told?.facts).toEqual([
            'e19c3f4 failed at “Health check”. Sokmo put b7e21d0 back, but that failed its check too.',
            'The server may be the problem.',
        ]);
        expect(kinds(told)).toEqual(['server', 'deploy-log']);
        const full = { ...failed, cause: 'server', findings: [{ message: 'The disk is full', action: 'Free space.' }] };
        expect(story({ site: down, latest: full as DeploymentRow })?.facts[1]).toBe('The disk is full. Free space.');
    });

    const away: DeploymentRow = {
        ...failed,
        cause: 'domain',
        findings: [
            {
                message: 'Visitors of shop.example.com see "too many redirects"',
                action: 'The likely cause is one setting at Cloudflare.',
            },
        ],
    };

    it('puts what is found now before the advice of an old deploy', () => {
        const live = { ...down, release_id: 2, release_sha: 'e19c3f4' };
        const old = /too many redirects|encryption|setting at Cloudflare/;
        const web = [daemon('web', 'failed')];
        for (const latest of [away, { ...away, reached: true }]) {
            const stopped = story({ site: live, latest, daemons: web });
            expect(stopped?.facts[0]).toBe('The web process does not run.');
            const app = story({ site: live, latest, reason: { part: 'app', text: 'The app answers 500.' } });
            expect(app?.facts[0]).toBe('The app answers 500.');
            for (const told of [stopped, app]) {
                expect(told?.facts.join(' ')).not.toMatch(old);
                expect(told?.facts.join(' ')).not.toContain('went live and failed');
            }
        }
        // Visitors came in between, so this outage is another one.
        const again = story({ site: live, latest: { ...away, reached: true }, rollbackSha: 'b7e21d0' });
        expect(again?.facts).toEqual(['Its health check gets no good answer.']);
        expect(story({ site: live, latest: away })?.facts.join(' ')).toMatch(old);
    });

    it('offers no way back from a version that works while its visitors do not come through', () => {
        const live = { ...down, release_id: 2, release_sha: 'e19c3f4' };
        const kept = 'e19c3f4 works, but visitors did not reach it, so Sokmo kept it live.';
        const before = story({ site: live, latest: away, rollbackSha: 'b7e21d0' });
        expect(before?.facts).toEqual([
            kept,
            'Visitors of shop.example.com see "too many redirects". The likely cause is one setting at Cloudflare.',
        ]);
        expect(kinds(before)).toEqual(['deploy-log']);

        // The look at the site is newer than the deploy.
        const reason = { part: 'visitors', text: 'Visitors land on another server.', repair: 'Change it.' } as const;
        const looked = story({ site: live, latest: away, rollbackSha: 'b7e21d0', reason });
        expect(looked?.facts).toEqual(['Visitors land on another server. Change it.', kept]);
        expect(kinds(looked)).toEqual(['deploy-log']);
        // Also when the last deploy failed for another reason, or worked.
        const other = story({ site: live, latest: failed, rollbackSha: 'b7e21d0', reason });
        expect(other?.facts).toEqual(['Visitors land on another server. Change it.']);
        expect(kinds(other)).toEqual(['deploy-log']);
        const long = story({ site: live, latest: { ...failed, status: 'succeeded' }, reason });
        expect(long?.facts).toEqual(['Visitors land on another server. Change it.']);
        expect(long?.step).toBeNull();
    });

    it('says nothing about it any more once the site is up', () => {
        const up = { ...site, release_id: 2, release_sha: 'e19c3f4' };
        expect(story({ site: up, latest: away })).toBeNull();
    });

    it('says where it stops, and only once that the app does not run', () => {
        const refused = { part: 'database', text: 'The database refuses the login of the app.' } as const;
        const stopped = { part: 'app', text: 'The app stopped by itself.' } as const;
        const daemons = [daemon('web', 'failed')];
        expect(story({ site: down, reason: refused })?.facts).toEqual([refused.text]);
        expect(story({ site: down, reason: stopped })?.facts).toEqual([stopped.text]);
        expect(story({ site: down, daemons, reason: stopped })?.facts).toEqual(['The web process does not run.']);
        expect(story({ site: down, daemons, reason: refused })?.facts).toEqual([
            'The web process does not run.',
            refused.text,
        ]);
    });

    it('says that a release was only tried, and never talks about a rollback then', () => {
        const trial: DeploymentStep[] = [
            { position: 4, key: 'try_release', label: 'Try the new release', status: 'failed' },
        ];
        const app = story({ site: down, latest: failed, steps: trial });
        expect(app?.facts.join(' ')).toContain('e19c3f4 failed at “Trial”, so Sokmo did not switch to it.');
        const server = story({ site: down, latest: { ...failed, cause: 'server' }, steps: trial });
        expect(server?.facts[0]).toBe(
            'e19c3f4 failed at “Trial”. The server has a problem, so Sokmo did not switch to it.',
        );
    });

    it('never says that a release went live when its trial failed, also when it is the live one', () => {
        const trial: DeploymentStep[] = [
            { position: 4, key: 'try_release', label: 'Try the new release', status: 'failed' },
        ];
        const again = { ...failed, release_id: 1, sha: 'b7e21d0' };
        const said = 'b7e21d0 failed at “Trial”. It is the live release, and its cached settings may have changed.';
        const told = story({ site: down, latest: again, steps: trial, rollbackSha: 'c0ffee0' });
        expect(told?.facts[0]).toBe(said);
        expect(kinds(told)).toEqual(['rollback', 'deploy-log']);
        expect(story({ latest: again, steps: trial })?.facts[0]).toBe(said);
        const server = story({ latest: { ...again, cause: 'server' }, steps: trial });
        expect(server?.facts[0]).toBe(`${said} The server has a problem.`);
    });

    it('offers a restart only when the web process stopped and this person may restart it', () => {
        const daemons = [daemon('web', 'failed')];
        const told = story({ site: down, daemons });
        expect(told?.facts).toEqual(['The web process does not run.']);
        expect(kinds(told)).toEqual(['restart-web', 'app-log']);
        expect(kinds(story({ site: down, daemons, canRestart: false }))).toEqual(['app-log']);
        expect(kinds(story({ site: down, daemons: [daemon('web', 'active'), daemon('worker', 'failed')] }))).toEqual([
            'app-log',
        ]);
    });

    it('stays down while the team was told so, also during the deploy that may fix it', () => {
        const told = story({
            site: { ...site, status: 'deploying' },
            latest: { ...failed, status: 'running' },
            toldDown: true,
        });
        expect(told?.title).toBe('This site is down.');
        expect(told?.step).toEqual({ kind: 'deploy-log', deployment: 'run', running: true });
    });

    it('says at once that the site answers again, and nothing else while Sokmo makes sure', () => {
        const told = story({ latest: failed, failedBuild: build, answersAgain: true });
        expect(told).toMatchObject({
            tone: 'ok',
            title: 'This site answers again.',
            facts: ['Making sure that it stays.'],
            step: null,
        });
        expect(told?.news).toBeUndefined();
        // What is wrong now goes first.
        expect(story({ site: down, answersAgain: true })?.title).toBe('This site is down.');
        const old = { ...site, running_sha: 'a1b2c3d' };
        expect(story({ site: old, answersAgain: true })?.tone).toBe('warn');
    });

    it('starts with the good news when a rollback worked', () => {
        const told = story({ latest: { ...failed, status: 'rolled_back', restored_healthy: true } });
        expect(told).toMatchObject({
            tone: 'ok',
            title: 'The site is up on b7e21d0.',
            facts: ['e19c3f4 failed at “Health check”, so Sokmo put b7e21d0 back.'],
            news: { tone: 'warn', text: 'e19c3f4 was rolled back.' },
        });
        expect(kinds(told)).toEqual(['deploy-log']);
    });

    it('says which commit is live after a build that failed on GitHub', () => {
        const told = story({ failedBuild: build });
        expect(told?.title).toBe('The site is up on b7e21d0.');
        expect(told?.facts).toEqual(['The build of a1b2c3d failed on GitHub, so it was not deployed.']);
        expect(told?.news).toEqual({ tone: 'bad', text: 'The build of a1b2c3d failed on GitHub.' });
        expect(told?.step).toEqual({ kind: 'build', url: build.url, sha: 'a1b2c3d' });

        const first = story({
            site: { ...site, status: 'waiting', release_id: null, release_sha: null },
            failedBuild: { ...build, reason: 'timed_out' },
        });
        expect(first).toMatchObject({ tone: 'warn', title: 'Nothing is live yet.' });
        expect(first?.news).toBeUndefined();
        expect(first?.facts[0]).toContain('took too long on GitHub');
    });

    it('offers the same build again while nothing is live', () => {
        const waiting = { ...site, status: 'waiting' as const, release_id: null, release_sha: null };
        expect(kinds(story({ site: waiting, latest: failed }))).toEqual(['deploy-log', 'redeploy']);
        expect(kinds(story({ site: waiting, latest: failed, canDeploy: false }))).toEqual(['deploy-log']);
    });

    it('warns about a site that is up only when the title names the problem', () => {
        expect(story({ latest: failed })).toMatchObject({
            tone: 'ok',
            news: { tone: 'bad', text: 'The deploy of e19c3f4 failed.' },
        });
        const told = story({ latest: { ...failed, cause: 'server' } });
        expect(told).toMatchObject({ tone: 'warn', title: 'The site is up, but its server needs a look.' });
        expect(told?.news).toBeUndefined();
    });

    it('takes the newer of a failed build and a failed deploy first', () => {
        expect(kinds(story({ latest: failed, failedBuild: build }))).toEqual(['build', 'deploy-log']);
        const older = { ...build, failed_at: '2026-12-21T09:00:00Z' };
        expect(kinds(story({ latest: failed, failedBuild: older }))).toEqual(['deploy-log', 'build']);
    });

    it('names both releases when the app did not follow the switch', () => {
        const behind = { ...site, running_sha: 'a1b2c3d' };
        const told = story({ site: behind, latest: failed });
        expect(told).toMatchObject({
            tone: 'warn',
            title: 'b7e21d0 is in place, but the app still runs a1b2c3d.',
        });
        expect(kinds(told)).toEqual(['restart-all', 'deploy-log']);
        expect(kinds(story({ site: behind, latest: failed, canRestart: false }))).toEqual(['deploy-log']);

        const alsoDown = story({ site: { ...down, running_sha: 'a1b2c3d' }, latest: failed });
        expect(alsoDown?.title).toBe('This site is down.');
        expect(alsoDown?.facts[0]).toContain('the app still runs a1b2c3d');
        expect(kinds(alsoDown)).toEqual(['restart-all', 'deploy-log']);
    });

    it('does not say that the app restarted when the panel only looked, after a restore', () => {
        const behind = { ...site, running_sha: 'a1b2c3d' };
        const at = (minutes: number) => new Date(Date.parse(failed.created_at) + minutes * 60_000).toISOString();
        const facts = (more: object) => story({ site: { ...behind, ...more }, latest: failed })?.facts.join(' ');
        expect(facts({ restored_at: at(1) })).toContain('it did not restart the app');
        expect(facts({ restored_at: at(-1) })).toContain('restarted the app once');
        expect(facts({})).toContain('restarted the app once');
    });

    it('does not call a site down when only the release is unknown', () => {
        const told = story({ site: { ...down, release_unknown: true, release_sha: null }, toldDown: true });
        expect(told).toMatchObject({ tone: 'warn', title: 'The live release is unknown.' });
        expect(kinds(told)).toEqual(['server']);
    });
});

describe('the banner of a deploy', () => {
    const deployment: DeploymentDetail = { ...failed, full_sha: 'e19c3f4', previous_sha: 'b7e21d0' };
    const missing = { summary: 'Run migrations failed', detail: 'MAIL_HOST isn’t set' };
    const tell = (props: Partial<Parameters<typeof deployStory>[0]> = {}) =>
        deployStory({
            deployment,
            site,
            steps,
            line: 17,
            newest: true,
            envKeys: [],
            canDeploy: true,
            canManage: true,
            ...props,
        });
    const live = { ...down, release_id: 2, release_sha: 'e19c3f4' };

    it('is only for a deploy that failed', () => {
        expect(tell({ deployment: { ...deployment, status: 'succeeded' } })).toBeNull();
        expect(tell({ deployment: { ...deployment, status: 'running' } })).toBeNull();
    });

    it('says first how the site is now, then links to the line with the error', () => {
        const told = tell({ cause: { summary: 'Check the site is up failed', detail: 'No 200 from /up' } });
        expect(told).toMatchObject({
            tone: 'ok',
            title: 'The site is up on b7e21d0.',
            said: 'No 200 from /up',
            step: { kind: 'log-line', line: 17 },
            more: [],
        });
    });

    it.each([
        ['app', 'The new release answered 5xx'],
        [null, 'The public address answered 502'],
        ['server', 'The disk is full'],
        ['domain', 'The domain has no DNS record yet'],
    ] as const)('keeps the migration warning beside a finding with cause %s', (cause, message) => {
        const warning = 'Its migrations have already run and were not reversed';
        const run = { ...deployment, cause, findings: [{ message, action: 'Check the log.' }] };
        const step = { summary: 'Check the site is up failed', message: `No 200 from /up. ${warning}` };
        for (const reason of [
            step,
            { ...step, detail: 'An earlier error' },
            { summary: step.summary, detail: step.message },
        ]) {
            const told = tell({ deployment: run, cause: reason });
            expect(told?.facts).toContain(`${message}. Check the log.`);
            expect(told?.facts.join(' ')).toContain(warning);
            expect(told?.said).toBeNull();
        }
        const rollback = { ...run, status: 'rolled_back' as const, restored_healthy: true };
        expect(tell({ deployment: rollback, cause: step })?.facts.join(' ')).toContain(warning);
        expect(
            tell({ deployment: run, cause: { ...step, message: 'No 200 from /up' } })?.facts.join(' '),
        ).not.toContain(warning);
    });

    it('offers the rollback first while the failed release is live and down', () => {
        const told = tell({ site: live, cause: missing, rollbackSha: 'b7e21d0' });
        expect(told?.tone).toBe('bad');
        expect(kinds(told)).toEqual(['rollback', 'environment', 'log-line']);
        expect(kinds(tell({ site: live, rollbackSha: 'b7e21d0', canDeploy: false }))).toEqual(['log-line']);
        expect(tell({ site: live })?.facts.at(-1)).toBe('There is no earlier healthy release to go back to.');
    });

    it('never offers to go back from a version that only its visitors do not reach', () => {
        const away = { ...deployment, cause: 'domain' } as const;
        const told = tell({ deployment: away, site: live, rollbackSha: 'b7e21d0' });
        expect(told?.tone).toBe('bad');
        expect(told?.facts).toEqual(['e19c3f4 works, but visitors did not reach it, so Sokmo kept it live.']);
        expect(kinds(told)).toEqual(['log-line']);
        expect(tell({ deployment: away, site: live })?.facts.join(' ')).not.toContain('to go back to');
        const other = tell({ deployment: { ...away, reached: true }, site: live });
        expect(other?.facts.at(-1)).toBe('Visitors reached it later, so this is another outage.');
        const later = tell({ deployment: away, site: { ...live, status: 'up' } });
        expect(later).toMatchObject({ tone: 'ok', news: { tone: 'warn', text: 'Visitors did not reach e19c3f4.' } });
    });

    it('says that the release of a failed trial is live only when it is', () => {
        const trial: DeploymentStep[] = [
            { position: 4, key: 'try_release', label: 'Try the new release', status: 'failed' },
        ];
        expect(tell({ steps: trial })?.facts[0]).toContain('so Sokmo did not switch to it.');
        expect(tell({ steps: trial, site: live })?.facts[0]).toContain('It is the live release');
        // It went live later.
        expect(tell({ steps: trial, site: live, newest: false })?.facts[0]).not.toContain('live release');
    });

    it('leads to the server and the guide about a full disk when a download did not fit', () => {
        const download: DeploymentStep[] = [
            { position: 1, key: 'download', label: 'Download the release', status: 'failed' },
        ];
        const finding = {
            message: 'The disk of the server is full',
            action: 'Free some space, then deploy again.',
        };
        const full = { ...deployment, cause: 'server', findings: [finding] } as const;
        const told = tell({ deployment: { ...full, findings: [finding] }, steps: download });
        expect(told?.facts).toEqual([
            'e19c3f4 failed at “Download”. The server has a problem, so Sokmo did not switch to it.',
            'The disk of the server is full. Free some space, then deploy again.',
        ]);
        expect(kinds(told)).toEqual(['server', 'log-line']);
        expect(told?.guide).toBe('disk-full');
        const same = tell({ deployment: { ...full, findings: [finding] }, steps: download, site: live });
        expect(same?.facts[0]).toBe('e19c3f4 failed at “Download”. The server has a problem.');
        const memory = { message: 'The server is out of memory', action: 'Reduce queue workers.' };
        expect(tell({ deployment: { ...full, findings: [memory] } })?.guide).toBe('failed-deploy');
        expect(tell({})?.guide).toBe('failed-deploy');
    });

    it('follows a missing key until it is set, then offers the deploy again', () => {
        expect(kinds(tell({ cause: missing }))).toEqual(['environment', 'log-line']);
        expect(kinds(tell({ cause: missing, canManage: false }))).toEqual(['log-line']);
        expect(kinds(tell({ cause: missing, envKeys: ['MAIL_HOST'] }))).toEqual(['redeploy', 'log-line']);
        expect(kinds(tell({ cause: missing, envKeys: ['MAIL_HOST'], canDeploy: false }))).toEqual(['log-line']);
    });

    it('does not ask for another APP_KEY, because the server can have one', () => {
        const told = tell({ cause: { summary: 'Run migrations failed', detail: 'APP_KEY is missing' } });
        expect(told?.facts.at(-1)).toContain('Sokmo makes APP_KEY on the server');
        expect(kinds(told)).toEqual(['log-line']);
    });

    it('says which PHP extension the release lacked, and offers to add it', () => {
        const lacks = (...extensions: { id: string | null; name: string; on: boolean }[]) => ({
            cause: { summary: 'Link failed', detail: '`ln -s …` failed with exit status 1: …', extensions },
        });
        const imagick = { id: 'imagick', name: 'imagick', on: false };
        const gmp = { id: 'gmp', name: 'gmp', on: false };
        const acme = { id: null, name: 'acme', on: false };
        const told = tell(lacks(imagick));
        expect(told?.facts.at(-1)).toBe('It needs the PHP extension imagick, and this site does not have it.');
        expect(told).toMatchObject({
            said: null,
            step: { kind: 'extensions', ids: ['imagick'], label: 'Add imagick' },
        });
        expect(tell(lacks(imagick, gmp))?.step).toMatchObject({ ids: ['imagick', 'gmp'], label: 'Add 2 extensions' });
        // A button only for what Sokmo offers, and only for who may press it.
        const both = tell(lacks(imagick, acme));
        expect(both?.facts.at(-1)).toBe(
            'It needs the PHP extensions imagick and acme, and this site does not have them. Sokmo does not offer acme.',
        );
        expect(both?.step).toMatchObject({ ids: ['imagick'] });
        expect(kinds(tell(lacks(acme)))).toEqual(['log-line']);
        expect(kinds(tell({ ...lacks(imagick), canManage: false }))).toEqual(['log-line']);
        // Added since: the next step is the deploy.
        const added = tell(lacks({ ...imagick, on: true }));
        expect(added?.facts.at(-1)).toBe('It needed the PHP extension imagick. The site has it now.');
        expect(kinds(added)).toEqual(['redeploy', 'log-line']);
        expect(kinds(tell({ ...lacks(imagick), newest: false }))).toEqual(['log-line']);
    });

    it('sends host key, server and GitHub problems to their own page', () => {
        const cause = (detail: string) => ({ summary: 'Download the release failed', detail });
        expect(kinds(tell({ cause: cause('SECURITY: the SSH host key of sg-1 changed') }))[0]).toBe('host-key');
        const server = tell({ deployment: { ...deployment, cause: 'server' } });
        expect(server).toMatchObject({ tone: 'warn', title: 'The site is up, but its server needs a look.' });
        expect(kinds(server)[0]).toBe('server');
        const github = { cause: cause('This team has no GitHub App yet.') };
        expect(kinds(tell(github))[0]).toBe('github');
        expect(kinds(tell({ ...github, canManage: false }))).toEqual(['log-line']);
    });

    it('offers nothing to fix on a deploy that a newer one replaced', () => {
        const told = tell({ newest: false, site: live, cause: missing, rollbackSha: 'b7e21d0' });
        expect(kinds(told)).toEqual(['log-line']);
        expect(told?.tone).toBe('warn');
        expect(told?.facts.at(-1)).toBe('A newer deploy came after this one.');
    });
});

describe('the line with the error', () => {
    const line = (n: number, msg: string, kind: LogLine['kind'] = 'err'): LogLine => ({ n, t: '', msg, kind });
    const log = [line(4, '$ migrate', 'info'), line(5, 'Running'), line(6, 'APP_KEY isn’t set'), line(7, 'exit 1')];

    it('is the one with the missing key, else the quoted one, else the first error', () => {
        expect(errorLine(log, { summary: 'Failed', detail: 'APP_KEY isn’t set' })).toBe(6);
        expect(errorLine(log, { summary: 'Failed', detail: 'exit 1' })).toBe(7);
        expect(errorLine(log, { summary: 'Failed', detail: 'something else' })).toBe(5);
        expect(errorLine(log)).toBe(5);
        expect(errorLine([line(1, 'fine', 'ok')])).toBeNull();
        const steps = [
            { ...line(1, 'warned'), step_key: 'migrate' },
            { ...line(2, 'refused'), step_key: 'health_check' },
        ];
        expect(errorLine(steps, null, 'health_check')).toBe(2);
        expect(errorLine(steps, null, 'restart')).toBe(1);
    });

    it('names a key only when the text names exactly one', () => {
        expect(missingEnvKey({ summary: 'APP_KEY is not set' })).toBe('APP_KEY');
        expect(missingEnvKey({ summary: 'APP_KEY or DB_URL is missing' })).toBeNull();
        expect(missingEnvKey({ summary: 'APP_KEY was read' })).toBeNull();
        expect(missingEnvKey({ summary: 'Checking required environment variable MAIL_HOST ... OK' })).toBeNull();
        expect(missingEnvKey({ summary: 'MAIL_HOST is required' })).toBe('MAIL_HOST');
        // The server takes 128 characters.
        const long = `PAYMENTS_${'X'.repeat(119)}`;
        expect(missingEnvKey({ summary: `${long} is not set` })).toBe(long);
        expect(missingEnvKey({ summary: `${long}X is not set` })).toBeNull();
    });
});

describe('a database that does not answer', () => {
    const databaseStopped = {
        kind: 'mysql',
        since: '2026-12-24T06:00:00Z',
        runs: false,
        server_id: 'db-1',
        server_name: 'db-1',
    } as const;

    it('is said together with a site that is up', () => {
        const told = story({ databaseStopped });
        expect([told?.tone, told?.title]).toEqual(['bad', 'The site is up, but its database does not answer.']);
        expect(told?.facts).toEqual(['MySQL on db-1 does not run. Pages that need data fail.']);
        expect(told?.step).toEqual({ kind: 'server', server: 'db-1' });
        expect(story({ databaseStopped: { ...databaseStopped, runs: true } })?.facts[0]).toContain(
            'MySQL on db-1 runs, but it takes no connections.',
        );
    });

    it('is why the site is down, said once', () => {
        const reason = { part: 'database', text: 'The database did not answer.' } as const;
        const told = story({ site: down, databaseStopped, reason });
        expect(told?.title).toBe('This site is down.');
        expect(told?.facts).toEqual(['Its database does not answer: MySQL on db-1 does not run.']);
        expect(told?.step).toEqual({ kind: 'server', server: 'db-1' });
    });

    it('has the guide of the reason that the banner says', () => {
        expect(story({ databaseStopped })?.guide).toBe('database-stopped');
        expect(story({ site: down, databaseStopped })?.guide).toBe('database-stopped');
        // The server of the app is away too, and the banner speaks of that one.
        const away = story({ site: { ...down, server_unreachable: true }, databaseStopped });
        expect(away?.facts[0]).toContain('does not answer');
        expect(away?.guide).toBe('server-silent');
        const visitors = { part: 'visitors', text: 'The domain leads elsewhere.' } as const;
        expect(story({ site: down, databaseStopped, reason: visitors })?.guide).toBe('site-down');
        expect(story({ site: down })?.guide).toBe('site-down');
        expect(story({ failedBuild: build })?.guide).toBeUndefined();
    });
});
