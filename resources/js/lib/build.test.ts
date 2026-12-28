import { describe, expect, it } from 'vite-plus/test';

import type {
    BuildOffer,
    BuildProblemCode,
    DeploymentBuild,
    DeploymentStep,
    LastBuild,
    ServerOption,
    SiteBuild,
    SiteDetail,
} from '@/types/models';

import { buildRefusal, buildWarning, suggestedPlace } from './build';
import {
    authProblem,
    buildChanges,
    keptDraft,
    buildParts,
    buildSummary,
    memoryUsed,
    memoryWarning,
    placeAdvice,
    savedDraft,
    wayOfPush,
} from './buildSettings';
import { buildAgainWith, buildReason, buildRepair } from './buildStory';
import { neverLive, stationNote, stations, timeLeft, trackSentence } from './buildTrack';
import type { Detection } from './findings';
import { releaseLook } from '@/components/Release';
import { composerStops, composerUsers } from './serverComposer';

const at = '2026-12-25T10:00:00Z';
const now = Date.parse(at);
const site = {
    name: 'shop',
    domain: 'shop.example.com',
    repository: 'acme/shop',
    branch: 'main',
    server_name: 'fra-app-1',
    status: 'up',
    builds_on: 'server',
    builds_frontend: true,
    release_sha: '4c1f9aa',
    health_path: '/up',
} as SiteDetail;

describe('a new site', () => {
    const app = (more: object) =>
        ({ workflow: false, server_build: { possible: true, reason: null }, ...more }) as Detection;
    const server = { build_problem: null } as ServerOption;

    it('is built on its server unless something speaks against it', () => {
        expect(suggestedPlace(app({}), server)).toBe('server');
        // It works already with that file.
        expect(suggestedPlace(app({ workflow: true }), server)).toBe('github');
        // GitHub did not say whether there is one.
        expect(suggestedPlace(app({ workflow: null }), server)).toBe('github');
        expect(suggestedPlace(app({}), { build_problem: 'Too old.' } as ServerOption)).toBe('github');
        expect(suggestedPlace(undefined, server)).toBe('github');
    });

    it('asks for more of the server only when the app has a frontend', () => {
        const frontend = { library: 'react', node: '26', manager: 'npm' };
        const withOne = app({ server_build: { possible: true, reason: null, frontend } });
        const old = { build_problem: null, frontend_refusal: 'Needs 0.19.0.' } as ServerOption;
        expect(buildRefusal(app({}), old)).toBeNull();
        expect(buildRefusal(withOne, old)).toBe('Needs 0.19.0.');
        const small = { build_problem: null, too_small: 'Needs 1 GB.' } as ServerOption;
        expect(buildRefusal(withOne, small)).toBeNull();
        expect(buildWarning(app({}), small)).toBeNull();
        expect(buildWarning(withOne, small)).toBe('Needs 1 GB.');
        expect(suggestedPlace(app({}), small)).toBe('server');
        expect(suggestedPlace(withOne, small)).toBe('github');
        expect(suggestedPlace(withOne, server)).toBe('server');
    });

    it('asks for a server with 2 GB only for Vue and Svelte', () => {
        const small = { build_problem: null, too_small: 'This app.', too_small_for_heavy: '2 GB.' } as ServerOption;
        const made = (library: string | null) =>
            app({ server_build: { possible: true, reason: null, frontend: { library, node: '26', manager: 'npm' } } });
        for (const [library, said] of [
            ['vue', '2 GB.'],
            ['svelte', '2 GB.'],
            ['react', 'This app.'],
            [null, 'This app.'],
        ])
            expect(buildWarning(made(library), small)).toBe(said);
        expect(buildWarning(made('vue'), server)).toBeNull();
        expect(buildWarning(app({}), small)).toBeNull();
        // A warning is no refusal: a person can still choose the server.
        expect(buildRefusal(made('vue'), small)).toBeNull();
    });

    it('says the reason of the app before the one of the server', () => {
        const old = { build_problem: 'Too old.' } as ServerOption;
        expect(buildRefusal(app({ server_build: { possible: false, reason: 'Needs Node.js.' } }), old)).toBe(
            'Needs Node.js.',
        );
        expect(buildRefusal(app({}), old)).toBe('Too old.');
        expect(buildRefusal(app({}), server)).toBeNull();
    });
});

const step = (key: string, status: DeploymentStep['status'], more: Partial<DeploymentStep> = {}): DeploymentStep => ({
    position: 1,
    key,
    label: key,
    status,
    duration_ms: null,
    ...more,
});
const build = (more: Partial<DeploymentBuild> = {}): DeploymentBuild => ({
    state: 'running',
    waits_for: null,
    can_stop: true,
    stopped_by: null,
    memory_mib: 600,
    peak_mib: null,
    problem: null,
    offer: null,
    ...more,
});

describe('the track of a deploy', () => {
    const steps = [
        step('build_code', 'ok', { duration_ms: 1000 }),
        step('build_packages', 'running', { started_at: at, typical_duration_ms: 9000 }),
        step('build_prepare', 'pending', { typical_duration_ms: 2000 }),
        step('build_pack', 'pending', { typical_duration_ms: 1000 }),
        step('migrate', 'pending', { typical_duration_ms: 1000 }),
        step('before_live', 'pending', { typical_duration_ms: 1000 }),
        step('try_release', 'pending', { typical_duration_ms: 1000 }),
        step('switch', 'pending', { typical_duration_ms: 1000 }),
        step('after_live', 'pending', { typical_duration_ms: 1000 }),
    ];

    it('has six stations, and puts the commands of the team where they run', () => {
        const list = stations(steps, true);
        expect(list.map(({ name, state }) => `${name} ${state}`)).toEqual([
            'Code ok',
            'Packages running',
            'Prepare pending',
            'Database pending',
            'Try it pending',
            'Live pending',
        ]);
        const keys = (name: string) => list.find((one) => one.name === name)!.steps.map(({ key }) => key);
        expect(keys('Database')).toEqual(['migrate', 'before_live']);
        expect(keys('Live')).toEqual(['switch', 'after_live']);
    });

    it('shows the frontend of an app that has one, between its packages and the rest', () => {
        const node = [
            step('build_node', 'ok', { duration_ms: 9000 }),
            step('build_frontend', 'running', { started_at: at }),
        ];
        const all = stations(steps.toSpliced(3, 0, ...node), true);
        expect(all.map(({ name }) => name)).toEqual([
            'Code',
            'Packages',
            'Frontend',
            'Prepare',
            'Database',
            'Try it',
            'Live',
        ]);
        expect(all[2]).toMatchObject({ state: 'running', ms: 9000 });
        expect(all[1].steps.map(({ key }) => key)).toEqual(['build_packages', 'build_prepare']);
        expect(all[3].steps.map(({ key }) => key)).toEqual(['build_pack']);
    });

    it('leaves out the try when the agent cannot do it', () => {
        const old = steps.filter(({ key }) => key !== 'try_release');
        expect(stations(old, true).map(({ name }) => name)).not.toContain('Try it');
        expect(trackSentence({ build: build(), site, steps: old, live: true })).toBe(
            'Visitors stay on 4c1f9aa until the new one is ready.',
        );
    });

    it('calls a step that was cut off failed, or stopped when somebody did it', () => {
        expect(stations(steps, false)[1].state).toBe('failed');
        expect(stations(steps, false, true)[1].state).toBe('stopped');
        // The panel closes the steps of a stopped build as skipped. Only the one it was at had begun.
        const closed = [
            step('build_code', 'ok', { duration_ms: 1000, started_at: at }),
            step('build_packages', 'skipped', { duration_ms: 1400, started_at: at }),
            step('build_prepare', 'skipped', { duration_ms: 0 }),
        ];
        const [, packages, prepare] = stations(closed, false, true);
        expect([packages.state, prepare.state]).toEqual(['stopped', 'pending']);
        expect(stationNote(packages, now, false)).toBe('stopped after 1.4\u00a0s');
    });

    it('says how long is left only when every step is known', () => {
        expect(timeLeft(steps, now + 2000)).toBe('about 15 s left');
        expect(timeLeft([...steps, step('restart', 'pending')], now)).toBeNull();
        expect(timeLeft([], now)).toBeNull();
    });

    it('says what a station does', () => {
        const [code, packages, , , tries, live] = stations(steps, true);
        expect(stationNote(code, now, true)).toBe('1.0\u00a0s');
        expect(stationNote(packages, now + 4000, true)).toBe('4\u00a0s, usually 9.0\u00a0s');
        expect(stationNote(tries, now, true, '/up')).toBe('/up');
        expect(stationNote(live, now, true)).toBe('in one step');
        expect(stationNote(live, now, false)).toBe('not reached');
    });

    it.each([
        ['the live release stays', {}, {}, 'Visitors stay on 4c1f9aa until the new one answers.'],
        [
            'nothing is live',
            {},
            { release_sha: null },
            'Nothing is live yet. The site opens when this release answers.',
        ],
        [
            'the site is down',
            {},
            { status: 'down' },
            'The site is down now. The new release takes its place when it is ready.',
        ],
        [
            'another site builds',
            { state: 'waiting', waits_for: { site_id: 'b', name: 'blog' } },
            {},
            'Waits for blog, which builds on fra-app-1 now.',
        ],
        [
            'a site builds that the reader may not see',
            { state: 'waiting', waits_for: { site_id: null, name: 'another site' } },
            {},
            'Waits for another site, which builds on fra-app-1 now.',
        ],
        ['it is next', { state: 'waiting' }, {}, 'The build starts in a moment.'],
    ])('says what visitors get while %s', (_, more, of, said) => {
        expect(
            trackSentence({
                build: build(more as Partial<DeploymentBuild>),
                site: { ...site, ...of } as SiteDetail,
                steps,
                live: true,
            }),
        ).toBe(said);
    });

    it('says when visitors have the new one, and that nobody saw one that ended before', () => {
        const live = [step('build_code', 'ok'), step('switch', 'ok'), step('health_check', 'running')];
        expect(trackSentence({ build: build(), site, steps: live, live: true })).toBe(
            'Visitors get the new release now. Sokmo checks that it answers.',
        );
        expect(trackSentence({ build: build({ state: 'failed' }), site, steps, live: false })).toBe(
            'Nobody has seen the new release.',
        );
        const failed = { status: 'failed' } as Parameters<typeof neverLive>[0];
        expect(neverLive(failed, steps)).toBe(true);
        expect(neverLive(failed, live)).toBe(false);
    });
});

describe('a build without a release', () => {
    const problem = (code: BuildProblemCode, missing: string[] = []) => ({
        code,
        text: 'The sentence of the panel.',
        missing,
        needed_mib: null,
        free_mib: null,
    });
    const repair = (more: Partial<DeploymentBuild>, may = true) =>
        buildRepair({
            build: build({ state: 'failed', ...more }),
            sha: 'b7e21d0ffff',
            site,
            canDeploy: may,
            canManage: may,
        });

    it('says why', () => {
        expect(buildReason(build({ state: 'failed', problem: problem('time') }))).toBe('The sentence of the panel.');
        expect(buildReason(build({ state: 'failed' }))).toBe('The build failed. The log says why.');
        expect(buildReason(build({ state: 'stopped', stopped_by: 'Ada' }))).toBe('Stopped by Ada.');
        expect(buildReason(build({ state: 'stopped' }))).toBe('Somebody stopped this build.');
    });

    it.each<[string, BuildOffer | null, object | null]>([
        ['memory', { kind: 'memory', memory_mib: 1200, from_disk_mib: null }, { memory_mib: 1200 }],
        ['an extension', { kind: 'extension', id: 'imagick', name: 'imagick' }, { extension: 'imagick' }],
        ['another try', { kind: 'again' }, {}],
        ['a sign-in', { kind: 'token' }, null],
        ['GitHub', { kind: 'github' }, null],
        ['nothing', null, null],
    ])('sends for %s only what the panel takes', (_, offer, body) => {
        expect(buildAgainWith(offer)).toEqual(body);
    });

    it('says the one step for a problem of the frontend', () => {
        const said = (words: string, code: BuildProblemCode) => repair({ problem: { ...problem(code), said: words } });
        expect(said('frontend_lock_mismatch', 'lock')).toMatchObject({ title: 'Push a new lock file' });
        expect(said('node_version', 'node')).toMatchObject({
            title: 'Choose another Node.js version',
            does: { kind: 'settings', tab: 'build' },
        });
        expect(said('node_library', 'node').text).toContain('apt install libatomic1');
        expect(said('frontend_failed', 'command')).toMatchObject({ does: { kind: 'log' }, again: true });
    });

    it('names the file that asks for a version of Node.js that does not exist', () => {
        const said = { ...problem('node'), said: 'node_version' };
        const from = repair({ problem: said, node_file: '.nvmrc' });
        expect(from).toMatchObject({
            title: 'Correct the Node.js version',
            text: '.nvmrc asks for it. Correct it there and push, or choose a version in the build settings and build again.',
            does: { kind: 'settings', label: 'Open the build settings', tab: 'build' },
        });
        const reader = repair({ problem: said, node_file: 'package.json' }, false);
        expect(reader.text).toBe(
            'package.json asks for it. Correct it there and push, or ask an owner or admin of the team to choose one.',
        );
        expect(repair({ problem: said }).text).toContain('Automatic takes the newest one');

        // An older commit was built again, and the newest one has no frontend: the settings have no version to choose.
        const old = (node_file: string | null) =>
            buildRepair({
                build: build({ state: 'failed', problem: said, node_file }),
                sha: 'b7e21d0ffff',
                site: { ...site, builds_frontend: false },
                canDeploy: true,
                canManage: true,
            });
        expect(old('.nvmrc')).toEqual({
            title: 'Correct the Node.js version',
            text: '.nvmrc asks for it. Correct it there and push.',
            does: { kind: 'log' },
        });
        expect(old(null).does).toEqual({ kind: 'log' });
    });

    it('gives more memory with one press, and says when it comes from the disk', () => {
        const more = repair({
            problem: problem('memory'),
            offer: { kind: 'memory', memory_mib: 1200, from_disk_mib: null },
        });
        expect(more.title).toBe('Give builds of this site 1.2\u00a0GB');
        expect(more.does).toMatchObject({ kind: 'build', label: 'Allow 1.2\u00a0GB and build again' });
        expect(more.text).not.toContain('disk');
        expect(repair({ offer: { kind: 'memory', memory_mib: 1200, from_disk_mib: 600 } }).text).toContain(
            'from the disk',
        );
    });

    it.each<[string, Partial<DeploymentBuild>, string, string | null]>([
        [
            'extension',
            { offer: { kind: 'extension', id: 'imagick', name: 'imagick' } },
            'Add the PHP extension imagick',
            'build',
        ],
        ['token', { offer: { kind: 'token' } }, 'Give this site the sign-in', 'settings'],
        ['node', { offer: { kind: 'github' } }, 'Build it with GitHub Actions', 'settings'],
        ['disk', { offer: { kind: 'again' } }, 'Build b7e21d0 again', 'build'],
        ['stopped', { state: 'stopped' }, 'Build b7e21d0 again', 'build'],
        ['php', { problem: problem('php') }, 'Choose a PHP version that fits', 'settings'],
        ['command', { problem: problem('command') }, 'Look at the error, then push again', 'log'],
        ['lock', { problem: problem('lock') }, 'Put it right in the code, then push', 'log'],
    ])('has one way on for %s', (_, more, title, kind) => {
        const found = repair(more);
        expect(found.title).toBe(title);
        expect(found.does?.kind).toBe(kind);
    });

    it('offers no build on the server when GitHub Actions builds the site now', () => {
        for (const offer of [{ kind: 'again' }, { kind: 'memory', memory_mib: 1200, from_disk_mib: null }] as const) {
            const { title, does, again } = buildRepair({
                build: build({ state: 'failed', offer }),
                sha: 'b7e21d0ffff',
                site: { server_name: 'fra-app-1', builds_on: 'github' },
                canDeploy: true,
                canManage: true,
            });
            expect(title).toBe('GitHub Actions builds this site now');
            expect(does).toEqual({ kind: 'log' });
            expect(again).toBeUndefined();
        }
    });

    it('names an extension that Sokmo does not have', () => {
        expect(repair({ problem: problem('extension', ['acme_pdf']) }).text).toBe('Sokmo does not offer acme_pdf.');
    });

    it('offers nothing that the reader may not do', () => {
        const offers: BuildOffer[] = [
            { kind: 'memory', memory_mib: 1200, from_disk_mib: null },
            { kind: 'extension', id: 'imagick', name: 'imagick' },
            { kind: 'token' },
            { kind: 'github' },
            { kind: 'again' },
        ];
        for (const offer of offers) {
            const { does, again } = repair({ offer }, false);
            expect(does).toBeNull();
            expect(again ?? false).toBe(false);
        }
    });

    it('is not red in a list when somebody stopped it', () => {
        expect(releaseLook({ status: 'failed', build_stopped: true }, false)).toEqual({
            state: 'stopped',
            word: 'Stopped',
            note: undefined,
            tone: 'neutral',
        });
        expect(releaseLook({ status: 'failed' }, false).tone).toBe('bad');
    });
});

const last = (more: Partial<LastBuild> = {}): LastBuild => ({
    deployment_id: 'd',
    sha: 'b7e21d0',
    state: 'built',
    at,
    total_ms: 12_000,
    peak_mib: 340,
    steps: { build_code: 1000, build_packages: 8000, build_prepare: 2000, build_pack: 500 },
    ...more,
});
const settings = (more: Partial<SiteBuild> = {}): SiteBuild => ({
    builds_on: 'server',
    refusal: null,
    frontend: null,
    frontend_refusal: null,
    too_small: null,
    too_small_for_heavy: null,
    commands: {
        install: { value: 'composer install', suggestion: 'composer install', custom: false },
        before_live: { value: null, suggestion: null, custom: false },
        after_live: { value: 'php artisan old', suggestion: null, custom: true },
    },
    has_composer_auth: false,
    memory: { limit_mib: 600, suggested_mib: 600, custom: false, peak_mib: 340, free_mib: 1300 },
    waiting_push: null,
    tries_first: true,
    composer: { version: '2.9.3', installs_first: false },
    last: [last()],
    ...more,
});

describe('the build settings', () => {
    it('sends only what changed, and null for what Sokmo suggests', () => {
        const saved = settings();
        const draft = savedDraft(saved);
        expect(buildChanges(saved, draft)).toEqual({});
        expect(
            buildChanges(saved, {
                memory: 800,
                commands: { install: ' composer dump-autoload ', before_live: '  ', after_live: '' },
                frontend: draft.frontend,
            }),
        ).toEqual({ install: 'composer dump-autoload', after_live: null, memory_mib: 800 });
        const custom = settings({ memory: { ...saved.memory, limit_mib: 1200, custom: true } });
        expect(buildChanges(custom, { ...savedDraft(custom), memory: 600 })).toEqual({ memory_mib: null });
        const own = settings({
            commands: { ...saved.commands, install: { value: 'make', suggestion: 'composer install', custom: true } },
        });
        const back = savedDraft(own);
        expect(buildChanges(own, { ...back, commands: { ...back.commands, install: '' } })).toEqual({ install: null });
    });

    it('keeps what somebody types when the settings are read again', () => {
        const before = settings();
        const typed = { ...savedDraft(before), memory: 800 };
        typed.commands = { ...typed.commands, install: 'make', before_live: 'php artisan one\nphp artisan two' };
        const after = settings({ memory: { ...before.memory, limit_mib: 900 } });
        expect(keptDraft(typed, before, after)).toEqual(typed);
        expect(keptDraft(savedDraft(before), before, after).memory).toBe(900);
        // On GitHub Actions these two fields are not on the page.
        const github = keptDraft(typed, before, { ...after, builds_on: 'github' });
        expect(github.memory).toBe(900);
        expect(github.commands).toEqual({ ...typed.commands, install: savedDraft(before).commands.install });
    });

    it.each<[string, Partial<SiteBuild>, string, boolean]>([
        ['finished', {}, 'The last build took 12\u00a0s.', false],
        ['without a time', { last: [last({ total_ms: null })] }, 'The last build finished.', false],
        ['none', { last: [] }, 'The next push is the first one that fra-app-1 builds.', false],
        ['failed', { last: [last({ state: 'failed' })] }, 'The last build did not finish.', true],
        ['stopped', { last: [last({ state: 'stopped' })] }, 'Somebody stopped the last build.', false],
        ['running', { last: [last({ state: 'running' })] }, 'A build is on its way.', false],
        ['waiting', { last: [last({ state: 'waiting' })] }, 'A build waits for its turn.', false],
        [
            'on GitHub',
            { builds_on: 'github' },
            'GitHub Actions builds each push, and Sokmo puts the result live.',
            false,
        ],
    ])('says first how the last build went: %s', (_, more, text, bad) => {
        expect(buildSummary(settings(more), 'fra-app-1')).toMatchObject({ text, bad });
    });

    it('warns when the memory is too little for the build or too much for the server', () => {
        expect(memoryWarning(settings(), 600, 'fra-app-1')).toBeNull();
        expect(memoryWarning(settings(), 300, 'fra-app-1')).toBe(
            'The last builds needed as much. The next one would stop.',
        );
        expect(memoryWarning(settings(), 1500, 'fra-app-1')).toBe(
            'More than fra-app-1 has free now. A large build would not fit.',
        );
        const unknown = settings({ memory: { ...settings().memory, peak_mib: null, free_mib: null } });
        expect(memoryWarning(unknown, 4096, 'fra-app-1')).toBeNull();
    });

    it('says what recent builds used, and not how many of them were counted', () => {
        const used = (more?: Partial<SiteBuild>) => memoryUsed(settings(more)).replaceAll('\u00a0', ' ');
        expect(used()).toBe('Recent builds used up to 340 MB');
        // The list shows fewer good builds than the server looked at.
        expect(used({ last: [last({ state: 'failed', peak_mib: 600 }), last({ peak_mib: 210 })] })).toBe(
            'Recent builds used up to 340 MB',
        );
        expect(used({ memory: { ...settings().memory, peak_mib: null } })).toBe('No build was measured yet.');
    });

    it('asks for 2 GB only for Vue and Svelte, whoever says which library it is', () => {
        const small = { too_small: 'This app.', too_small_for_heavy: '2 GB.' };
        const found = (library: string | null) =>
            ({ state: 'found', library }) as unknown as NonNullable<SiteBuild['frontend']>;
        const branch = (library: 'react' | 'vue' | 'svelte' | null) => ({
            possible: true,
            reason: null,
            frontend: { library, node: '26', manager: 'npm' as const },
        });
        const cases: ['react' | 'vue' | 'svelte' | null, string][] = [
            ['vue', '2 GB.'],
            ['svelte', '2 GB.'],
            ['react', 'This app.'],
            [null, 'This app.'],
        ];
        for (const [library, said] of cases) {
            expect(placeAdvice(settings({ ...small, frontend: found(library) })).said).toBe(said);
            // No build has read the code yet, and the branch says it.
            expect(placeAdvice(settings(small), branch(library)).said).toBe(said);
            expect(placeAdvice(settings(small), branch(library)).refused).toBe(false);
        }
        // The code of the branch changed since the last build.
        expect(placeAdvice(settings({ ...small, frontend: found('react') }), branch('vue')).said).toBe('2 GB.');
        expect(placeAdvice(settings({ ...small, frontend: found('vue') }), branch('react')).said).toBe('This app.');
        expect(placeAdvice(settings(small)).said).toBeNull();
        expect(placeAdvice(settings({ frontend: found('vue') })).said).toBeNull();
    });

    it('draws the way of a push as it really is', () => {
        const words = (more: Partial<SiteBuild>) =>
            wayOfPush(site, settings(more)).map(({ name, about }) => `${name}: ${about}`);
        expect(words({})).toEqual([
            'acme/shop: Sends the code of main.',
            'fra-app-1: Builds it, away from the site.',
            'The new release answers first: Tried beside the live one.',
            'shop.example.com: Changes in one step.',
        ]);
        expect(words({ tries_first: false }).slice(2)).toEqual([
            'shop.example.com: Changes in one step.',
            'Then the new release is tried: If it does not answer, the old one comes back.',
        ]);
        expect(words({ builds_on: 'github' }).slice(0, 2)).toEqual([
            'acme/shop: Builds it with GitHub Actions.',
            'fra-app-1: Gets the finished release.',
        ]);
        expect(words({ composer: { version: null, installs_first: true } })[1]).toBe(
            'fra-app-1: Installs Composer once, then builds it.',
        );
    });

    it('takes only a sign-in that Composer can read', () => {
        expect(authProblem(' ')).toBe('Paste the content of your auth.json.');
        for (const wrong of ['token123', '[]', '{}', '"text"', 'null'])
            expect(authProblem(wrong)).toContain('auth.json');
        expect(authProblem('{"github-oauth":{"github.com":"x"}}')).toBeNull();
    });

    it('splits a build into its packages and the rest', () => {
        expect(buildParts(last())).toEqual({ packages: 8000, other: 4000 });
        // The packages of both languages.
        expect(buildParts(last({ steps: { build_packages: 4000, build_node: 6000 } })).packages).toBe(10_000);
        expect(buildParts(last({ total_ms: null, steps: {} }))).toEqual({ packages: 0, other: 0 });
    });
});

describe('Composer on a server', () => {
    const composer = {
        version: '2.9.3',
        chosen: false,
        before: '2.9.2',
        newest: '2.9.4',
        sites: [],
        changing: null,
        error: null,
    };

    it('shows only the versions that are there', () => {
        expect(composerStops(composer).map(({ is, version }) => `${is} ${version}`)).toEqual([
            'before 2.9.2',
            'now 2.9.3',
            'newest 2.9.4',
        ]);
        expect(composerStops({ ...composer, before: null, newest: '2.9.3' })).toEqual([
            { is: 'now', version: '2.9.3', about: 'in use, the newest' },
        ]);
        // Nobody knows whether there is a newer one.
        expect(composerStops({ ...composer, before: null, newest: null })[0].about).toBe('in use');
    });

    it('shows a version once after somebody went back from the newest', () => {
        const back = { ...composer, version: '2.9.2', chosen: true, before: '2.9.4' };
        expect(composerStops(back)).toEqual([
            { is: 'now', version: '2.9.2', about: 'in use, chosen' },
            { is: 'newest', version: '2.9.4', about: 'the newest' },
        ]);
        // The one that somebody confirmed stays there until the server has it.
        expect(composerStops({ ...back, changing: 'before' })[0]).toMatchObject({ is: 'before', version: '2.9.4' });
    });

    it('names a few sites and counts many', () => {
        expect(composerUsers([])).toBe('No site builds with it now');
        expect(composerUsers(['shop'])).toBe('shop builds with it');
        expect(composerUsers(['shop', 'blog'])).toBe('shop and blog build with it');
        expect(composerUsers(Array.from({ length: 400 }, (_, n) => `s${n}`))).toBe(
            's0, s1 and 398 more sites build with it',
        );
    });
});
