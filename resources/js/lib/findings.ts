import type { BuildFile } from '@/lib/buildFile';
import { checkPath } from '@/lib/validate';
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

/** Apps that Sokmo knows by name and cannot run. */
export const otherApps = {
    nextjs: 'Next.js',
    nuxt: 'Nuxt',
    sveltekit: 'SvelteKit',
    remix: 'Remix',
    react_router: 'React Router',
    astro: 'Astro',
    gatsby: 'Gatsby',
    docusaurus: 'Docusaurus',
    angular: 'Angular',
    expo: 'Expo',
    react_native: 'React Native',
    electron: 'Electron',
    strapi: 'Strapi',
    nestjs: 'NestJS',
    fastify: 'Fastify',
    hono: 'Hono',
    express: 'Express',
    vite: 'Vite',
    react: 'React',
    lumen: 'Lumen',
    symfony: 'Symfony',
    drupal: 'Drupal',
    wordpress: 'WordPress',
    cakephp: 'CakePHP',
    codeigniter: 'CodeIgniter',
    php_package: 'PHP package',
    django: 'Django',
    fastapi: 'FastAPI',
    flask: 'Flask',
    rails: 'Ruby on Rails',
    phoenix: 'Phoenix',
};
export type OtherApp = keyof typeof otherApps;

/** An app in a folder of the repository. */
export interface FolderApp {
    folder: string;
    kind: AppKind | null;
    other: OtherApp | null;
}

/** `more`: folders that were left out. `unread`: they could not be read. */
export interface FolderApps {
    list: FolderApp[];
    more: number;
    unread: boolean;
}

export interface PhpChoice {
    version: string;
    state: 'new' | 'suggested' | 'supported' | 'security_only' | 'ended';
    /** The days of its last fixes of all kinds and of its last security fixes, such as "2027-12-31". */
    all_until: string;
    until: string;
    allowed: boolean;
    /** The package that does not accept it. Empty when the app itself does not. */
    blocked_by?: string | null;
}

export interface PhpFindings {
    asked: Answer<string>;
    choices: PhpChoice[];
    suggested: string | null;
    reason: 'newest' | 'platform' | 'app' | 'package' | 'only' | 'unknown';
    package: string | null;
    /** What it needs and a person can add to the site. */
    addable_extensions: string[];
    /** What it needs and Sokmo does not offer. */
    missing_extensions: string[];
}

/** The versions Sokmo installs, for every app. */
export interface PhpDefaults {
    suggested: string;
    choices: Omit<PhpChoice, 'allowed' | 'blocked_by'>[];
}

/** What Sokmo read in a repository (`services/recognise`). */
export interface Project {
    kind: Answer<AppKind>;
    lacking: { file: string; needs: string }[];
    other?: OtherApp | null;
    looks_like: string | null;
    laravel: Answer<string>;
    /** The main version of Laravel in a PHP app, when its files say which one it gets. */
    laravel_major?: number | null;
    language: Answer<string>;
    php: PhpFindings | null;
    frontend: Answer<{ pages: 'inertia' | 'livewire' | 'views'; library: 'react' | 'vue' | 'svelte' | null }>;
    package_manager: Answer<PackageManager>;
    node: Answer<string>;
    database: Answer<AppDatabase>;
    running: { feature: AppFeature; certainty: Certainty; file: string; supported: boolean }[];
    /** What says that its code uses Redis itself, such as `laravel/horizon`. */
    redis?: Answer<string>;
    /** Whether a Rust app has the driver in it. Nothing for every other app. */
    built_with_redis?: boolean | null;
    environment: { file: string; names: number; asked: string[]; more: number } | null;
    unread: string[];
}

/** Whether the server of a site can build the app, and what builds its frontend there. */
export interface ServerBuild {
    possible: boolean;
    reason: string | null;
    frontend?: { library: 'react' | 'vue' | 'svelte' | null; node: string; manager: PackageManager } | null;
}

export interface Detection {
    runtime: Runtime | null;
    binary: string | null;
    go_command: string | null;
    workflow: boolean | null;
    workflow_file?: string | null;
    /** Whether a push to the branch starts it. Nothing when Sokmo cannot tell. */
    builds_branch?: boolean | null;
    /** The PHP version the workflow builds with. */
    workflow_php?: string | null;
    program?: Answer<string>;
    /** Missing when the repository could not be read. */
    project?: Project | null;
    /** Only when the top of the repository is no app that Sokmo runs. */
    apps?: FolderApps | null;
    /** Without a workflow: the one to add. Several when Sokmo could not read what the app is. */
    build_files?: BuildFile[];
    /** Whether its own server can build this app, and why not. */
    server_build?: ServerBuild;
}

export interface Finding {
    id: 'app' | 'language' | 'program' | 'build' | 'pages' | 'assets' | 'database' | 'background' | 'keys';
    label: string;
    value: string;
    certainty: Certainty;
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
        case 'platform':
            return 'composer.json is made for this version, in config.platform.php.';
        case 'app':
            return `The newest your app accepts. It asks for ${asked}.`;
        case 'package':
            return 'The newest that every package of your app accepts.';
        case 'only':
            return `Your app asks for ${asked}. It is new, so some extensions may not work yet.`;
        case 'unknown':
            return 'The one for new sites. Your app does not say which versions it accepts.';
    }
}

function language(project: Project, kind: AppKind): Finding {
    const { value, file } = project.language;
    const name = languages[kind];
    return {
        id: 'language',
        label: name,
        value: value ? `${name} ${value}` : `The newest ${name}`,
        certainty: value ? 'found' : 'not_found',
        file,
        word: value ? undefined : 'No version set',
        note: value ? undefined : `Each build uses the newest ${name} of that day. That is fine for most apps.`,
    };
}

/** How many names the card shows before it counts the rest. */
const KEYS = 4;

/** What Sokmo says about the app, one line for each thing, in the order a person asks. */
/** `onServer`: its own server builds the site, so a workflow does not matter. */
export function findings(detection: Detection, onServer = false): Finding[] {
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
    // The version of PHP is a choice, with a field of its own.
    if (kind !== 'laravel_php') lines.push(language(project, kind));
    if (onServer) {
        lines.push({ id: 'build', label: 'Build', value: 'On its server', certainty: 'found' });
    } else if (detection.workflow !== null) {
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
        const files = new Set(project.running.map((one) => one.file));
        lines.push({
            id: 'background',
            label: 'Background',
            value: project.running.map((one) => features[one.feature]).join(' · '),
            certainty: project.running.some((one) => one.certainty === 'guessed') ? 'guessed' : 'found',
            file: files.size === 1 ? [...files][0] : null,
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
            note: 'Only you know these.',
        });
    }
    return lines;
}

/** One thing the app is made of, with a mark of its own (`PartMark`). */
export interface Part {
    id: 'inertia' | 'livewire' | 'react' | 'vue' | 'svelte' | PackageManager | AppDatabase | AppFeature;
    guess: boolean;
}

/** The app at a glance: its name with the version, and what it is made of. What is missing stays away. */
export function atAGlance(project: Project): { name: string; parts: Part[] } {
    const kind = project.kind.value;
    if (!kind) return { name: '', parts: [] };
    const { laravel, frontend, package_manager, database, running } = project;
    const release = laravel.certainty === 'found' && laravel.value;
    const part = (id: Part['id'] | null | undefined, certainty: Certainty): Part[] =>
        id ? [{ id, guess: certainty === 'guessed' }] : [];
    const pages = frontend.value?.pages;
    return {
        name: [appName(kind), release && (/^\d+\.\d+/.exec(release)?.[0] ?? release)].filter(Boolean).join(' '),
        parts: [
            ...part(pages === 'livewire' ? 'livewire' : null, frontend.certainty),
            ...part(frontend.value?.library ?? (pages === 'inertia' ? 'inertia' : null), frontend.certainty),
            ...part(package_manager.value, package_manager.certainty),
            ...part(database.value, database.certainty),
            // The others have a line of their own.
            ...running.filter((one) => one.supported).flatMap((one) => part(one.feature, one.certainty)),
        ],
    };
}

/** What Sokmo looked for in a repository without a Laravel app, and what it met there. */
export function lookedFor(project: Project | null | undefined) {
    return (
        [
            ['rust', 'Cargo.toml'],
            ['go', 'go.mod'],
            ['php', 'composer.json'],
        ] as const
    ).map(([runtime, file]) => {
        const needs = project?.lacking.find((one) => one.file === file)?.needs;
        const unread = !project || project.unread.includes(file);
        return {
            runtime,
            file,
            state: needs ? ('lacking' as const) : unread ? ('unread' as const) : ('missing' as const),
            text: needs ? `No ${needs} in it` : unread ? 'Could not be read' : 'Not there',
        };
    });
}

/** "Sokmo cannot run Reverb yet." */
export function cannotRun(project: Project): string | undefined {
    const others = project.running.filter((one) => !one.supported).map((one) => features[one.feature]);
    return others.length ? `Sokmo cannot run ${listed(others)} yet.` : undefined;
}

/** The versions to choose from when no composer.json says more. */
export function anyPhp({ suggested, choices }: PhpDefaults): PhpFindings {
    return {
        asked: { value: null, certainty: 'not_found', file: null },
        choices: choices.map((choice) => ({ ...choice, allowed: true })),
        suggested,
        reason: 'newest',
        package: null,
        addable_extensions: [],
        missing_extensions: [],
    };
}

/** What a PHP app needs that the server or the build does not give it yet. `detection`: only when GitHub builds it. */
export function phpNeeds(php: PhpFindings, chosen: string | null, detection?: Detection): string[] {
    const { addable_extensions: add, missing_extensions: missing } = php;
    const built = detection?.workflow ? detection.workflow_php : null;
    return [
        add.length > 0 &&
            `Your app needs the PHP extension${add.length > 1 ? 's' : ''} ${listed(add)}. Add ${add.length > 1 ? 'them' : 'it'} on the PHP page of the site before the first deploy.`,
        missing.length > 0 &&
            `Your app needs the PHP extension${missing.length > 1 ? 's' : ''} ${listed(missing)}, which Sokmo does not offer. A deploy stops without ${missing.length > 1 ? 'them' : 'it'}.`,
        built &&
            chosen &&
            built !== chosen &&
            `Your build uses PHP ${built}. Set PHP_VERSION to ${chosen} in ${detection?.workflow_file ?? 'the build workflow'}, or choose ${built} here.`,
    ].filter((need) => need !== false && need !== null && need !== '') as string[];
}

/** Laravel answers on `/up` from version 11. An older app has only its own pages. */
export function healthPath(project: Project | null | undefined): string {
    return (project?.laravel_major ?? 11) < 11 ? '/' : '/up';
}

export function deployCheck(path: string, project?: Project): string | undefined {
    if (path === '/up' || checkPath(path)) return;
    const reason =
        project?.laravel.certainty === 'found' && path === healthPath(project)
            ? ` because Laravel ${project.laravel_major} has no /up`
            : '';
    return `Sokmo checks the page ${path} after each deploy${reason}. It has to open without sign-in.`;
}

/** How many names in `.env.example` only a person can fill in. */
export function keysToAdd(project: Project): number {
    return project.environment ? project.environment.asked.length + project.environment.more : 0;
}

/** Why a repository has no picture of its app. `lookedFor` shows the files. */
export function notLaravel(project: Project): string {
    const files = lookedFor(project);
    if (files.some((one) => one.state === 'unread')) return 'Sokmo could not tell what this app is';
    if (project.other === 'php_package') return 'This is a PHP package, not an app';
    if (project.other) return `This is ${named(project.other)} app`;
    if (files.some((one) => one.state === 'lacking')) return 'This does not look like a Laravel app';
    return project.looks_like
        ? `This looks like ${project.looks_like}, not a Laravel app`
        : 'No Laravel app at the top of this branch';
}

/** "a Next.js", "an Astro". */
function named(app: OtherApp) {
    const name = otherApps[app];
    return `${/^[AEIOU]/.test(name) ? 'an' : 'a'} ${name}`;
}

/** Why this repository cannot become a site: what Sokmo found, and what it needs in its place. */
export function whyNot(project: Project, apps?: FolderApps | null): { title: string; text: string; app?: OtherApp } {
    const runs = 'Sokmo runs Laravel apps, in PHP, Rust and Go.';
    const { other } = project;
    if (other && other !== 'php_package') {
        return { title: notLaravel(project), text: `${runs} It cannot run ${otherApps[other]} yet.`, app: other };
    }
    if (!other && apps?.list.length) {
        const [first, second] = apps.list;
        return second
            ? { title: `${apps.list.length} apps here, and none is a Laravel app`, text: runs }
            : {
                  title: `The app in ${first.folder} is ${named(first.other!)} app`,
                  text: `${runs} It cannot run ${otherApps[first.other!]} yet.`,
                  app: first.other!,
              };
    }
    const [lack] = project.lacking;
    if (lack && !other) {
        return { title: notLaravel(project), text: `${runs} The ${lack.file} here has no ${lack.needs} in it.` };
    }
    const text = apps?.unread ? `${runs} It could not look into the folders of this one.` : runs;
    return { title: notLaravel(project), text, app: other ?? undefined };
}

/** What the form took from the repository. A person can change each of them. */
export interface FilledIn {
    app: string;
    program: string | null;
    php: string | null;
    health: string;
}

const filledNames: Record<keyof FilledIn, string> = {
    app: 'App',
    program: 'Program',
    php: 'PHP',
    health: 'Health path',
};

/** What another branch changed in the form, without the values that a person chose (`own`). */
export function changedWithBranch(before: FilledIn, now: FilledIn, own: Partial<Record<keyof FilledIn, boolean>>) {
    return (Object.keys(filledNames) as (keyof FilledIn)[])
        .filter((id) => !own[id] && before[id] !== now[id] && before[id] && now[id])
        .map((id) => ({ id, name: filledNames[id], from: before[id]!, to: now[id]! }));
}
