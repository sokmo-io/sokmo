import { expect, it } from 'vite-plus/test';
import {
    databaseNote,
    findings,
    notLaravel,
    phpReason,
    type Answer,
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
const line = (from: Detection, id: string, runs = true) => findings(from, runs).find((one) => one.id === id);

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
    // What Sokmo suggests is not something that the repository says.
    expect(line(app, 'language')).toMatchObject({ value: 'PHP 8.5', certainty: 'suggested' });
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
        'The package acme/pdf does not accept a newer one yet.',
    );
    const none = { ...php, suggested: null, reason: 'app' as const };
    expect(phpReason(none)).toBe('Your app accepts none of the versions Sokmo installs, 8.3 to 8.6.');
    const app = detection({
        kind: found('laravel_php', 'composer.json'),
        php: { ...none, missing_extensions: ['imagick', 'rdkafka'] },
    });
    expect(line(app, 'language')).toMatchObject({ value: 'No version fits', certainty: 'not_found' });
    expect(line(app, 'language')?.note).toContain('does not install imagick and rdkafka');
});

it('says what Sokmo cannot run, and promises nothing for an app it cannot run at all', () => {
    const running = (['scheduler', 'horizon', 'reverb'] as const).map((feature) => ({
        feature,
        certainty: 'found' as const,
        file: 'composer.json',
        supported: feature === 'scheduler',
    }));
    const environment = { file: '.env.example', names: 9, asked: ['A', 'B', 'C', 'D', 'E', 'F'], more: 3 };
    const app = detection({ running, environment });
    expect(line(app, 'background')?.note).toBe('Sokmo cannot run Horizon and Reverb yet.');
    expect(line(app, 'keys')).toMatchObject({ value: 'A, B, C, D and 5 more' });
    expect(line(app, 'keys')?.note).toContain('after you create the site');
    expect(line(app, 'background', false)?.note).toBeUndefined();
    expect(line(app, 'keys', false)?.note).toBe('Only you know these.');
});

it('warns about a database that Sokmo does not set up', () => {
    const with_ = (database: Project['database']) => databaseNote({ ...project, database });
    expect(databaseNote(project)).toBeUndefined();
    expect(databaseNote(null)).toBeUndefined();
    expect(with_({ value: 'mysql', certainty: 'guessed', file: '.env.example' })).toBe(
        '.env.example names MySQL. Sokmo sets up PostgreSQL. To keep MySQL, choose None and enter your own server later.',
    );
    expect(with_(found('mariadb', 'Cargo.toml'))).toContain('Your app is built for MariaDB');
    expect(with_({ value: 'sqlite', certainty: 'guessed', file: '.env.example' })).toContain('has to support');
});

it('says what is missing when it is not a Laravel app', () => {
    const other = { ...project, kind: missing };
    const lacking = [{ file: 'composer.json', needs: 'laravel/framework' }];
    expect(notLaravel({ ...other, lacking }).detail).toContain('composer.json does not have laravel/framework');
    expect(notLaravel({ ...other, looks_like: 'Python' }).detail).toContain('It looks like Python.');
    // A file that did not arrive says nothing about the app.
    expect(notLaravel({ ...other, unread: ['composer.json'] }).title).toBe('Sokmo could not tell what this app is');
});
