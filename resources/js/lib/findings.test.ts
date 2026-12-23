import { expect, it } from 'vite-plus/test';
import {
    atAGlance,
    cannotRun,
    databaseNotes,
    findings,
    healthPath,
    keysToAdd,
    lookedFor,
    notLaravel,
    phpBlocked,
    phpNeeds,
    phpReason,
    type Answer,
    type AppDatabase,
    type AppFeature,
    type Detection,
    type PhpFindings,
    type Project,
} from './findings';

const found = <T>(value: T, file: string): Answer<T> => ({ value, certainty: 'found', file });
const missing = { value: null, certainty: 'not_found' as const, file: null };

const php: PhpFindings = {
    asked: found('^8.3', 'composer.json'),
    choices: [
        { version: '8.6', state: 'new', allowed: true },
        { version: '8.5', state: 'suggested', allowed: true },
        { version: '8.4', state: 'supported', allowed: true },
        { version: '8.3', state: 'security_only', allowed: true },
    ],
    suggested: '8.5',
    reason: 'newest',
    package: null,
    missing_extensions: [],
};

const project: Project = {
    kind: found('laravel_rust', 'Cargo.toml'),
    lacking: [],
    looks_like: null,
    laravel: found('0.4.0', 'Cargo.lock'),
    language: missing,
    php: null,
    frontend: found({ pages: 'inertia', library: 'react' }, 'package.json'),
    package_manager: found('npm', 'package-lock.json'),
    node: found('24.21.0', '.nvmrc'),
    database: found('postgresql', 'Cargo.toml'),
    running: [],
    environment: null,
    unread: [],
};

const detection = (changes: Partial<Project>, rest: Partial<Detection> = {}): Detection => ({
    runtime: 'rust',
    binary: 'shop',
    go_command: null,
    workflow: true,
    workflow_file: 'sokmo.yml',
    program: found('shop', '.github/workflows/sokmo.yml'),
    project: { ...project, ...changes },
    ...rest,
});
const line = (from: Detection, id: string) => findings(from).find((one) => one.id === id);

it('says one thing on each line, with the file that says it', () => {
    expect(findings(detection({})).map(({ label, value, file }) => [label, value, file])).toEqual([
        ['App', 'Laravel for Rust 0.4.0', 'Cargo.lock'],
        ['Program', 'shop', 'sokmo.yml'],
        ['Rust', 'The newest Rust', null],
        ['Build', 'GitHub Actions', 'sokmo.yml'],
        ['Pages', 'Inertia with React', 'package.json'],
        ['Assets', 'npm · Node 24.21.0', 'package-lock.json'],
        ['Database', 'PostgreSQL', 'Cargo.toml'],
    ]);
    expect(findings(detection({ kind: missing }))).toEqual([]);
    expect(findings({ ...detection({}), project: null })).toEqual([]);
});

it('never shows a guess as a fact', () => {
    const guess = { value: '^13.0', certainty: 'guessed' as const, file: 'composer.json' };
    const app = detection({ kind: found('laravel_php', 'composer.json'), laravel: guess, php });
    expect(line(app, 'app')).toMatchObject({ value: 'Laravel ^13.0', certainty: 'guessed' });
    // The version of PHP is a choice, so it is not in this list.
    expect(line(app, 'language')).toBeUndefined();
    expect(line(app, 'program')).toBeUndefined();
    const go = detection({}, { program: { value: 'api', certainty: 'guessed', file: 'cmd' } });
    expect(line(go, 'program')?.certainty).toBe('guessed');
    expect(line(detection({}, { workflow: false, workflow_file: null }), 'build')).toMatchObject({
        certainty: 'not_found',
        value: 'No build workflow yet',
    });
    expect(line(detection({}, { workflow: null }), 'build')).toBeUndefined();
});

it('gives the reason for a PHP version', () => {
    expect(phpReason(php)).toContain('fully support');
    expect(phpReason({ ...php, suggested: '8.4', reason: 'app', asked: found('<8.5', 'composer.json') })).toBe(
        'The newest your app accepts. It asks for PHP <8.5.',
    );
    expect(phpReason({ ...php, suggested: '8.4', reason: 'package', package: 'acme/pdf' })).toBe(
        'The newest that every package of your app accepts.',
    );
    const none = { ...php, suggested: null, reason: 'app' as const };
    expect(phpReason(none)).toBe('Your app accepts none of the versions Sokmo installs, 8.3 to 8.6.');
    expect(phpReason({ ...php, reason: 'platform' })).toContain('config.platform.php');
});

it('says what a PHP app still needs', () => {
    const app = detection({}, { workflow: true, workflow_file: 'deploy.yml', workflow_php: '8.4' });
    expect(phpNeeds({ ...php, missing_extensions: ['imagick', 'rdkafka'] }, '8.5', app)).toEqual([
        expect.stringContaining('extensions imagick and rdkafka, which Sokmo does not install'),
        expect.stringContaining('Set PHP_VERSION to 8.5 in deploy.yml, or choose 8.4'),
    ]);
    expect(phpNeeds(php, '8.4', app)).toEqual([]);
    expect(phpNeeds(php, '8.5', detection({}, { workflow: false }))).toEqual([]);
});

it('checks the health of an app before Laravel 11 on its first page', () => {
    const laravel = (value: string | null) =>
        healthPath(
            detection({
                kind: found('laravel_php', 'composer.json'),
                laravel: value ? found(value, 'composer.lock') : missing,
            }).project,
        );
    expect([laravel('10.48.2'), laravel('^10.0'), laravel('12.1'), laravel(null), healthPath(null)]).toEqual([
        '/',
        '/',
        '/up',
        '/up',
        '/up',
    ]);
});

const run = (...names: AppFeature[]) =>
    names.map((feature) => ({
        feature,
        certainty: 'found' as const,
        file: 'composer.json',
        supported: feature === 'queue' || feature === 'scheduler',
    }));

const parts = (of: Project) => atAGlance(of).parts.map(({ id, guess }) => (guess ? `${id}?` : id));

it('shows the app with a mark for each thing, without what is missing', () => {
    const app = { ...project, running: run('queue', 'scheduler') };
    expect(atAGlance(app).name).toBe('Laravel for Rust 0.4');
    expect(parts(app)).toEqual(['react', 'npm', 'postgresql', 'queue', 'scheduler']);
    expect(parts({ ...project, frontend: missing, package_manager: missing, database: missing })).toEqual([]);
    expect(atAGlance({ ...project, kind: missing })).toEqual({ name: '', parts: [] });
});

it('keeps a guess a guess there, and leaves out what it cannot run', () => {
    const guess = <T>(value: T) => ({ value, certainty: 'guessed' as const, file: 'x' });
    const app = {
        ...project,
        laravel: guess('0.4'),
        database: guess('mysql' as const),
        running: run('queue', 'reverb'),
    };
    expect(atAGlance(app).name).toBe('Laravel for Rust');
    expect(parts(app)).toEqual(['react', 'npm', 'mysql?', 'queue']);
    const php = {
        ...project,
        kind: found('laravel_php' as const, 'composer.json'),
        laravel: found('13.4.1', 'composer.lock'),
        frontend: found({ pages: 'livewire' as const, library: null }, 'composer.json'),
        running: run('horizon', 'scheduler'),
    };
    expect(atAGlance(php).name).toBe('Laravel 13.4');
    expect(parts(php)).toEqual(['livewire', 'npm', 'postgresql', 'scheduler']);
});

it('counts the keys and names what Sokmo cannot run', () => {
    const environment = { file: '.env.example', names: 9, asked: ['A', 'B', 'C', 'D', 'E', 'F'], more: 3 };
    expect(line(detection({ environment }), 'keys')).toMatchObject({ value: 'A, B, C, D and 5 more' });
    expect(keysToAdd({ ...project, environment })).toBe(9);
    expect(keysToAdd(project)).toBe(0);
    expect(cannotRun({ ...project, running: run('scheduler', 'horizon', 'reverb') })).toBe(
        'Sokmo cannot run Horizon and Reverb yet.',
    );
    expect(cannotRun({ ...project, running: run('queue') })).toBeUndefined();
});

it('warns about a database that Sokmo does not set up', () => {
    const notes = (value: AppDatabase, certainty: 'found' | 'guessed') =>
        databaseNotes({ ...project, database: { value, certainty, file: 'x' } });
    expect(databaseNotes(project)).toEqual({});
    expect(databaseNotes(null)).toEqual({});
    expect(notes('mysql', 'guessed')).toEqual({
        now: 'Your app probably uses MySQL. Sokmo sets up PostgreSQL.',
        field: 'To keep MySQL, choose None and enter your own server later.',
    });
    expect(notes('mariadb', 'found').now).toContain('Your app is built for MariaDB');
    expect(notes('sqlite', 'found').now).toContain('has to support');
    // Every new Laravel app starts with it, so it is nothing to stop for.
    expect(notes('sqlite', 'guessed').now).toBeUndefined();
    expect(notes('sqlite', 'guessed').field).toContain('has to support');
});

it('shows what it looked for when it is not a Laravel app', () => {
    const other = { ...project, kind: missing };
    const states = (of: Project | null) => lookedFor(of).map(({ file, text }) => `${file}: ${text}`);
    const lacking = [{ file: 'composer.json', needs: 'laravel/framework' }];
    expect(notLaravel({ ...other, lacking })).toBe('This does not look like a Laravel app');
    expect(states({ ...other, lacking })).toEqual([
        'Cargo.toml: Not there',
        'go.mod: Not there',
        'composer.json: No laravel/framework in it',
    ]);
    expect(notLaravel({ ...other, looks_like: 'Python' })).toBe('This looks like Python, not a Laravel app');
    expect(notLaravel(other)).toBe('No Laravel app at the top of this branch');
    // A file that did not arrive says nothing about the app.
    const unread = { ...other, unread: ['composer.json'] };
    expect(notLaravel(unread)).toBe('Sokmo could not tell what this app is');
    expect(states(unread)[2]).toBe('composer.json: Could not be read');
    expect(lookedFor(null).every((one) => one.state === 'unread')).toBe(true);
});

it('names the packages that hold a PHP version back, one time each', () => {
    const choices = ['8.6', '8.5'].map((version) => ({
        version,
        state: 'supported' as const,
        allowed: false,
        blocked_by: 'acme/pdf',
    }));
    expect(phpBlocked({ ...php, choices: [...choices, php.choices[2]] })).toEqual([
        'acme/pdf does not accept 8.6 and 8.5.',
    ]);
    expect(phpBlocked(php)).toEqual([]);
});
