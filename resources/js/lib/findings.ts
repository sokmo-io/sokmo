import type { Runtime } from '@/types/models';

export type Certainty = 'found' | 'guessed' | 'not_found';

/** One thing about an app, and the file in its repository that says it. */
export interface Answer<T> {
    value: T | null;
    certainty: Certainty;
    file: string | null;
}

export type AppKind = 'laravel_rust' | 'laravel_go' | 'laravel_php';
export type AppDatabase = 'postgresql' | 'mysql' | 'mariadb' | 'sqlite' | 'sqlserver';
export type AppFeature = 'queue' | 'scheduler' | 'horizon' | 'octane' | 'reverb';
export type PackageManager = 'npm' | 'pnpm' | 'yarn' | 'bun';

export interface PhpChoice {
    version: string;
    state: 'new' | 'suggested' | 'supported' | 'security_only' | 'ended';
    allowed: boolean;
}

export interface PhpFindings {
    asked: Answer<string>;
    choices: PhpChoice[];
    suggested: string | null;
    reason: 'newest' | 'app' | 'package' | 'only' | 'unknown';
    package: string | null;
    missing_extensions: string[];
}

/** What Sokmo read in a repository (`services/recognise`). */
export interface Project {
    kind: Answer<AppKind>;
    lacking: { file: string; needs: string }[];
    looks_like: string | null;
    laravel: Answer<string>;
    language: Answer<string>;
    php: PhpFindings | null;
    frontend: Answer<{ pages: 'inertia' | 'livewire' | 'views'; library: 'react' | 'vue' | 'svelte' | null }>;
    package_manager: Answer<PackageManager>;
    node: Answer<string>;
    database: Answer<AppDatabase>;
    running: { feature: AppFeature; certainty: Certainty; file: string; supported: boolean }[];
    environment: { file: string; names: number; asked: string[]; more: number } | null;
    unread: string[];
}

export interface Detection {
    runtime: Runtime | null;
    binary: string | null;
    go_command: string | null;
    workflow: boolean | null;
    workflow_file?: string | null;
    program?: Answer<string>;
    /** Missing when the repository could not be read. */
    project?: Project | null;
}

export interface Finding {
    id: 'app' | 'language' | 'program' | 'build' | 'pages' | 'assets' | 'database' | 'background' | 'keys';
    label: string;
    value: string;
    certainty: Certainty | 'suggested';
    file?: string | null;
    note?: string;
    /** In place of "Not found" or "Guess". */
    word?: string;
}

export const databaseNames: Record<AppDatabase, string> = {
    postgresql: 'PostgreSQL',
    mysql: 'MySQL',
    mariadb: 'MariaDB',
    sqlite: 'SQLite',
    sqlserver: 'SQL Server',
};

const languages: Record<AppKind, string> = { laravel_rust: 'Rust', laravel_go: 'Go', laravel_php: 'PHP' };
const libraries = { react: 'React', vue: 'Vue', svelte: 'Svelte' };
const managers: Record<PackageManager, string> = { npm: 'npm', pnpm: 'pnpm', yarn: 'Yarn', bun: 'Bun' };
const features: Record<AppFeature, string> = {
    queue: 'Queue worker',
    scheduler: 'Scheduler',
    horizon: 'Horizon',
    octane: 'Octane',
    reverb: 'Reverb',
};

export function listed(names: string[]) {
    return names.length < 2 ? (names[0] ?? '') : `${names.slice(0, -1).join(', ')} and ${names.at(-1)}`;
}

export function appName(kind: AppKind) {
    return kind === 'laravel_php' ? 'Laravel' : `Laravel for ${languages[kind]}`;
}

/** Why this PHP version is the suggested one, or why there is none. */
export function phpReason(php: PhpFindings): string {
    const asked = php.asked.value ? `PHP ${php.asked.value}` : 'another PHP version';
    if (!php.suggested) {
        const newest = php.choices[0]?.version;
        const oldest = php.choices.at(-1)?.version;
        const wants = php.reason === 'package' && php.package ? `The package ${php.package}` : 'Your app';
        return `${wants} accepts none of the versions Sokmo installs, ${oldest} to ${newest}.`;
    }
    switch (php.reason) {
        case 'newest':
            return 'The newest that Laravel and its usual extensions fully support.';
        case 'app':
            return `The newest your app accepts. It asks for ${asked}.`;
        case 'package':
            return `${php.package ? `The package ${php.package}` : 'A package'} does not accept a newer one yet.`;
        case 'only':
            return `Your app asks for ${asked}. It is new, so some extensions may not work yet.`;
        case 'unknown':
            return 'The one for new sites. Your app does not say which versions it accepts.';
    }
}

function language(project: Project, kind: AppKind): Finding {
    if (project.php) {
        const { suggested, missing_extensions: missing } = project.php;
        const extensions = missing.length ? ` Sokmo does not install ${listed(missing)}, which your app needs.` : '';
        return {
            id: 'language',
            label: 'PHP',
            value: suggested ? `PHP ${suggested}` : 'No version fits',
            certainty: suggested ? 'suggested' : 'not_found',
            word: suggested ? undefined : 'Check composer.json',
            file: project.php.asked.file,
            note: phpReason(project.php) + extensions,
        };
    }
    const { value, file } = project.language;
    const name = languages[kind];
    return {
        id: 'language',
        label: name,
        value: value ? `${name} ${value}` : `The newest ${name}`,
        certainty: value ? 'found' : 'not_found',
        file,
        word: value ? undefined : 'No version set',
    };
}

/** How many names the card shows before it counts the rest. */
const KEYS = 4;

/**
 * What Sokmo says about the app, one line for each thing, in the order a person asks. `runs` is false
 * for an app that Sokmo cannot run yet: then nothing is promised.
 */
export function findings(detection: Detection, runs = true): Finding[] {
    const project = detection.project;
    const kind = project?.kind.value;
    if (!project || !kind) return [];
    const lines: Finding[] = [
        {
            id: 'app',
            label: 'App',
            value: [appName(kind), project.laravel.value].filter(Boolean).join(' '),
            certainty: project.laravel.certainty === 'guessed' ? 'guessed' : 'found',
            file: project.laravel.file ?? project.kind.file,
        },
    ];
    if (kind !== 'laravel_php') {
        const program = detection.program;
        lines.push({
            id: 'program',
            label: 'Program',
            value: detection.binary ?? '',
            certainty: detection.binary ? (program?.certainty ?? 'found') : 'not_found',
            // The folder of the workflows is the same for every repository.
            file: program?.file?.replace('.github/workflows/', ''),
        });
    }
    lines.push(language(project, kind));
    if (kind !== 'laravel_php' && detection.workflow !== null) {
        lines.push({
            id: 'build',
            label: 'Build',
            value: detection.workflow ? 'GitHub Actions' : 'No build workflow yet',
            certainty: detection.workflow ? 'found' : 'not_found',
            file: detection.workflow_file,
            word: detection.workflow ? undefined : 'Needed for the first deploy',
        });
    }
    const page = project.frontend.value;
    if (page) {
        const views = kind === 'laravel_php' ? 'Blade' : 'HTML templates';
        const pages = { inertia: 'Inertia', livewire: 'Livewire', views }[page.pages];
        lines.push({
            id: 'pages',
            label: 'Pages',
            value: page.library ? `${pages} with ${libraries[page.library]}` : pages,
            certainty: project.frontend.certainty,
            file: project.frontend.file,
        });
    }
    const manager = project.package_manager;
    if (manager.value) {
        const node = project.node.value && `Node ${project.node.value}`;
        const inline = node && node.length <= 16;
        lines.push({
            id: 'assets',
            label: 'Assets',
            value: managers[manager.value] + (inline ? ` · ${node}` : ''),
            certainty: manager.certainty,
            file: manager.file,
            note: node && !inline ? node : undefined,
        });
    }
    const database = project.database;
    if (database.value) {
        lines.push({
            id: 'database',
            label: 'Database',
            value: databaseNames[database.value],
            certainty: database.certainty,
            file: database.file,
        });
    }
    if (project.running.length) {
        const others = project.running.filter((one) => !one.supported).map((one) => features[one.feature]);
        const files = new Set(project.running.map((one) => one.file));
        lines.push({
            id: 'background',
            label: 'Background',
            value: project.running.map((one) => features[one.feature]).join(' · '),
            certainty: project.running.some((one) => one.certainty === 'guessed') ? 'guessed' : 'found',
            file: files.size === 1 ? [...files][0] : null,
            note: runs && others.length ? `Sokmo cannot run ${listed(others)} yet.` : undefined,
        });
    }
    if (project.environment?.asked.length) {
        const { asked, file } = project.environment;
        const more = asked.length - KEYS + project.environment.more;
        lines.push({
            id: 'keys',
            label: 'Your keys',
            value: asked.slice(0, KEYS).join(', ') + (more > 0 ? ` and ${more} more` : ''),
            certainty: 'found',
            file,
            note: runs ? 'Only you know these. Add them after you create the site.' : 'Only you know these.',
        });
    }
    return lines;
}

/** What to do when the app expects another database than the one Sokmo sets up. */
export function databaseNote(project: Project | null | undefined): string | undefined {
    const { value, certainty, file } = project?.database ?? {};
    if (!value || value === 'postgresql') return;
    const name = databaseNames[value];
    const expects = certainty === 'found' ? `Your app is built for ${name}` : `${file} names ${name}`;
    return value === 'sqlite'
        ? `${expects}. Sokmo sets up PostgreSQL, which your app has to support.`
        : `${expects}. Sokmo sets up PostgreSQL. To keep ${name}, choose None and enter your own server later.`;
}

/** "This is not a Laravel app", with what is missing. */
export function notLaravel(project: Project): { title: string; detail: string } {
    if (project.unread.some((file) => ['composer.json', 'Cargo.toml', 'go.mod'].includes(file))) {
        return {
            title: 'Sokmo could not tell what this app is',
            detail: `${listed(project.unread)} could not be read. Try again, or fill in the form yourself.`,
        };
    }
    if (project.lacking.length) {
        return {
            title: 'This does not look like a Laravel app',
            detail: `${listed(project.lacking.map(({ file, needs }) => `${file} does not have ${needs}`))}. Sokmo runs Laravel apps today.`,
        };
    }
    return {
        title: 'No Laravel app at the top of this branch',
        detail:
            (project.looks_like ? `It looks like ${project.looks_like}. ` : '') +
            'Sokmo looks for composer.json, Cargo.toml or go.mod there. Try another branch if the app is on one.',
    };
}
